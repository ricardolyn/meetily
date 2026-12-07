// Decides, window by window, when the user is talking over someone or
// jumping in too fast. Pure (no Tauri, no CoreAudio) so it is unit-testable.
//
// Input comes from the per-channel VADs, which keep reporting speech for
// HANGOVER_MS after real silence; every "others stopped" time is corrected
// for that, so the thresholds below are real time.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeKind {
    /// Started talking while they were talking.
    Overlap,
    /// The overlap ended because they stopped: you took the floor.
    CutOff,
    /// Started talking too soon after they stopped.
    QuickJumpIn,
    /// A short comment ("yeah", "right") while they kept talking.
    Interjection,
}

/// A nudge and the numbers that explain it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nudge {
    pub kind: NudgeKind,
    /// Gap after they stopped (jump-in), how long you overlapped before
    /// they stopped (cut-off), or how long your comment was (interjection).
    pub ms: u32,
    /// Interruptions in the last 5 minutes, this one included.
    pub recent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardDecision {
    Nudge(Nudge),
    Mute,
    Unmute,
    /// Listen mode started (true) or ended (false).
    ListenMode(bool),
}

/// What the VADs and the mic level say about one window.
#[derive(Debug, Clone, Copy)]
pub struct WindowInput {
    pub me_vad: bool,
    pub others_vad: bool,
    pub mic_rms: f32,
    /// How much audio this step covers.
    pub ms: u64,
}

/// The VADs keep reporting speech this long after real silence.
const HANGOVER_MS: u64 = 400;
/// Starting to speak sooner than this after others really stopped is a
/// quick jump-in.
const QUICK_JUMP_IN_MS: u64 = 700;
/// Others quiet this long (real time) ends a mute.
const UNMUTE_SILENCE_MS: u64 = 1000;
/// Never keep the mic muted longer than this.
const MAX_MUTE_MS: u64 = 30_000;
/// Mic VAD gaps shorter than this are pauses inside one utterance.
const MIC_GAP_MS: u64 = 300;
/// −35 dBFS: quieter mic windows don't start an utterance.
const MIC_FLOOR_RMS: f32 = 0.0178;
/// Interruptions are counted over this window for escalation.
const ESCALATION_WINDOW_MS: u64 = 300_000;
/// How long listen mode lasts.
const LISTEN_MODE_MS: u64 = 60_000;

/// Where the user's current utterance stands. Each utterance yields at
/// most one counted interruption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Utterance {
    /// Not speaking (or not loud enough yet).
    Idle,
    /// Started while others' VAD was on; it may only be their hangover.
    Pending { start: u64 },
    /// Confirmed talking over someone.
    Overlapping {
        start: u64,
        overlap_ms: u64,
        last_me: u64,
    },
    /// Already judged; nothing more happens until it ends.
    Settled,
}

/// The user's settings for the guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GuardConfig {
    /// Talking over someone this long mutes the mic.
    pub mute_after_ms: u64,
    /// Whether repeated interruptions start listen mode.
    pub listen_mode: bool,
    /// Interruptions within 5 minutes that start listen mode.
    pub listen_after: usize,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            mute_after_ms: 1000,
            listen_mode: true,
            listen_after: 3,
        }
    }
}

pub struct InterruptGuard {
    mute_allowed: bool,
    config: GuardConfig,
    /// Start time of the current step, in ms of audio.
    now: u64,
    /// Length of the current step (a VAD frame), in ms.
    step: u64,
    utterance: Utterance,
    me_quiet_ms: u64,
    others_was_speaking: bool,
    /// Time of the window where others' VAD last went quiet.
    others_fell_at: Option<u64>,
    others_quiet_ms: u64,
    /// How long the mic has been muted, when it is.
    muted_ms: Option<u64>,
    interruptions: u32,
    /// Times of interruptions in the escalation window.
    recent: std::collections::VecDeque<u64>,
    /// When listen mode ends, while it is on.
    listen_until: Option<u64>,
}

impl InterruptGuard {
    pub fn new(mute_allowed: bool, config: GuardConfig) -> Self {
        Self {
            mute_allowed,
            config,
            now: 0,
            step: 0,
            utterance: Utterance::Idle,
            me_quiet_ms: MIC_GAP_MS,
            others_was_speaking: false,
            others_fell_at: None,
            others_quiet_ms: 0,
            muted_ms: None,
            interruptions: 0,
            recent: std::collections::VecDeque::new(),
            listen_until: None,
        }
    }

    /// Process one window and return what should happen now.
    pub fn on_window(&mut self, input: WindowInput) -> Vec<GuardDecision> {
        self.step = input.ms;
        let others_fell = self.others_was_speaking && !input.others_vad;
        self.track_others(input.others_vad, others_fell);

        let mut out = Vec::new();
        if self.listen_until.is_some_and(|until| self.now >= until) {
            self.listen_until = None;
            out.push(GuardDecision::ListenMode(false));
        }
        if self.muted_ms.is_some() {
            out.extend(self.while_muted());
        } else {
            self.track_me(input, &mut out);
            let loud = input.me_vad && input.mic_rms >= MIC_FLOOR_RMS;
            self.judge_utterance(loud, input.others_vad, &mut out);
        }
        self.now += self.step;
        out
    }

    /// Forget the current utterance and unmute if muted, keeping the count,
    /// the escalation history and listen mode. Used when the guard is
    /// switched off or the user unmutes by hand.
    pub fn reset(&mut self) -> Option<GuardDecision> {
        let was_muted = self.muted_ms.is_some();
        let recent = std::mem::take(&mut self.recent);
        *self = Self {
            interruptions: self.interruptions,
            now: self.now,
            recent,
            listen_until: self.listen_until,
            ..Self::new(self.mute_allowed, self.config)
        };
        was_muted.then_some(GuardDecision::Unmute)
    }

    pub fn is_muted(&self) -> bool {
        self.muted_ms.is_some()
    }

    /// The mic can't be muted after all: forget a mute in progress (without
    /// an `Unmute`) and stop muting for the rest of the session, so nudges
    /// carry on.
    pub fn mute_unavailable(&mut self) {
        self.mute_allowed = false;
        if self.muted_ms.take().is_some() {
            self.utterance = Utterance::Settled;
        }
    }

    /// Interruptions (overlaps and quick jump-ins) so far.
    pub fn interruptions(&self) -> u32 {
        self.interruptions
    }

    fn track_others(&mut self, others_vad: bool, others_fell: bool) {
        if others_fell {
            self.others_fell_at = Some(self.now);
        }
        self.others_quiet_ms = if others_vad {
            0
        } else {
            self.others_quiet_ms + self.step
        };
        self.others_was_speaking = others_vad;
    }

    fn while_muted(&mut self) -> Option<GuardDecision> {
        let muted_ms = self.muted_ms.map_or(self.step, |ms| ms + self.step);
        self.muted_ms = Some(muted_ms);
        let others_done = self.others_quiet_ms >= UNMUTE_SILENCE_MS - HANGOVER_MS;
        if !others_done && muted_ms < MAX_MUTE_MS {
            return None;
        }
        self.muted_ms = None;
        self.utterance = Utterance::Idle;
        self.me_quiet_ms = MIC_GAP_MS;
        Some(GuardDecision::Unmute)
    }

    fn track_me(&mut self, input: WindowInput, out: &mut Vec<GuardDecision>) {
        if input.me_vad {
            self.me_quiet_ms = 0;
            if let Utterance::Overlapping {
                start, overlap_ms, ..
            } = self.utterance
            {
                self.utterance = Utterance::Overlapping {
                    start,
                    overlap_ms,
                    last_me: self.now,
                };
            }
            return;
        }
        self.me_quiet_ms += self.step;
        if self.me_quiet_ms < MIC_GAP_MS {
            return;
        }
        // The utterance ended while still overlapping (so under the mute
        // threshold): a short comment over them ("yeah", "right").
        if let Utterance::Overlapping { start, last_me, .. } = self.utterance {
            out.push(self.follow_up(NudgeKind::Interjection, last_me + self.step - start));
        }
        self.utterance = Utterance::Idle;
    }

    fn judge_utterance(&mut self, loud: bool, others_vad: bool, out: &mut Vec<GuardDecision>) {
        match self.utterance {
            Utterance::Idle if loud => self.start_utterance(others_vad, out),
            Utterance::Idle | Utterance::Settled => {}
            Utterance::Pending { start } => self.judge_pending(start, others_vad, out),
            Utterance::Overlapping {
                start,
                overlap_ms,
                last_me,
            } => self.judge_overlap(start, overlap_ms, last_me, others_vad, out),
        }
    }

    fn start_utterance(&mut self, others_vad: bool, out: &mut Vec<GuardDecision>) {
        if others_vad {
            self.utterance = Utterance::Pending { start: self.now };
            return;
        }
        self.utterance = Utterance::Settled;
        let Some(fell_at) = self.others_fell_at else {
            return;
        };
        let gap = self.now - fell_at.saturating_sub(HANGOVER_MS);
        if gap < QUICK_JUMP_IN_MS {
            // Never muted, even in listen mode: it may be an answer.
            self.interruption(NudgeKind::QuickJumpIn, gap, out);
        }
    }

    fn judge_pending(&mut self, start: u64, others_vad: bool, out: &mut Vec<GuardDecision>) {
        // Their VAD fell less than HANGOVER_MS after we started, so they had
        // really stopped before we did: a jump-in, not an overlap.
        if !others_vad {
            self.utterance = Utterance::Settled;
            self.interruption(NudgeKind::QuickJumpIn, 0, out);
            return;
        }
        if self.now - start < HANGOVER_MS {
            return;
        }
        self.utterance = Utterance::Overlapping {
            start,
            overlap_ms: self.now - start,
            last_me: self.now - self.me_quiet_ms,
        };
        self.interruption(NudgeKind::Overlap, 0, out);
        if self.listen_until.is_some() {
            self.mute(out);
        }
    }

    fn judge_overlap(
        &mut self,
        start: u64,
        overlap_ms: u64,
        last_me: u64,
        others_vad: bool,
        out: &mut Vec<GuardDecision>,
    ) {
        if !others_vad {
            // They gave up the floor while you were talking over them.
            let real_stop = self.now.saturating_sub(HANGOVER_MS);
            out.push(self.follow_up(NudgeKind::CutOff, real_stop.saturating_sub(start)));
            self.utterance = Utterance::Settled;
            return;
        }
        let overlap_ms = overlap_ms + self.step;
        if overlap_ms < self.config.mute_after_ms {
            self.utterance = Utterance::Overlapping {
                start,
                overlap_ms,
                last_me,
            };
            return;
        }
        self.mute(out);
    }

    fn mute(&mut self, out: &mut Vec<GuardDecision>) {
        self.utterance = Utterance::Settled;
        if self.mute_allowed {
            self.muted_ms = Some(0);
            out.push(GuardDecision::Mute);
        }
    }

    /// A new interruption: count it, and start listen mode on the third in
    /// the escalation window.
    fn interruption(&mut self, kind: NudgeKind, ms: u64, out: &mut Vec<GuardDecision>) {
        self.interruptions += 1;
        self.recent.push_back(self.now);
        while self
            .recent
            .front()
            .is_some_and(|&at| at + ESCALATION_WINDOW_MS < self.now)
        {
            self.recent.pop_front();
        }
        out.push(self.follow_up(kind, ms));
        let escalate = self.config.listen_mode && self.recent.len() >= self.config.listen_after;
        if escalate && self.listen_until.is_none() {
            self.listen_until = Some(self.now + LISTEN_MODE_MS);
            out.push(GuardDecision::ListenMode(true));
        }
    }

    /// A nudge about the current interruption, without counting a new one.
    fn follow_up(&self, kind: NudgeKind, ms: u64) -> GuardDecision {
        GuardDecision::Nudge(Nudge {
            kind,
            ms: u32::try_from(ms).unwrap_or(u32::MAX),
            recent: u32::try_from(self.recent.len()).unwrap_or(u32::MAX),
        })
    }
}

/// Root mean square level of a window.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0_f32;
    for sample in samples {
        sum += sample * sample;
    }
    (sum / samples.len() as f32).sqrt()
}

/// Whether sound from this output device comes out of a loudspeaker, where
/// the mic would pick it up. `transport` is the CoreAudio transport type as
/// its four-character code.
pub fn is_loudspeaker(transport: [u8; 4], output_name: &str) -> bool {
    match &transport {
        // Built-in covers both the speakers and the headphone jack.
        b"bltn" => !output_name.to_lowercase().contains("headphone"),
        b"hdmi" | b"dprt" | b"airp" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: f32 = 0.1;

    /// Decisions without their numbers, for compact assertions.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum K {
        Overlap,
        CutOff,
        JumpIn,
        Interjection,
        Mute,
        Unmute,
        ListenOn,
        ListenOff,
    }

    fn k(decision: GuardDecision) -> K {
        match decision {
            GuardDecision::Nudge(Nudge {
                kind: NudgeKind::Overlap,
                ..
            }) => K::Overlap,
            GuardDecision::Nudge(Nudge {
                kind: NudgeKind::CutOff,
                ..
            }) => K::CutOff,
            GuardDecision::Nudge(Nudge {
                kind: NudgeKind::QuickJumpIn,
                ..
            }) => K::JumpIn,
            GuardDecision::Nudge(Nudge {
                kind: NudgeKind::Interjection,
                ..
            }) => K::Interjection,
            GuardDecision::Mute => K::Mute,
            GuardDecision::Unmute => K::Unmute,
            GuardDecision::ListenMode(true) => K::ListenOn,
            GuardDecision::ListenMode(false) => K::ListenOff,
        }
    }

    /// Drives a guard window by window and records each decision with the
    /// index of the window that produced it.
    struct Driver {
        guard: InterruptGuard,
        window: usize,
        log: Vec<(usize, GuardDecision)>,
        step_ms: u64,
    }

    impl Driver {
        fn new(mute_allowed: bool) -> Self {
            Self::with_config(mute_allowed, GuardConfig::default())
        }

        fn with_config(mute_allowed: bool, config: GuardConfig) -> Self {
            Self {
                guard: InterruptGuard::new(mute_allowed, config),
                window: 0,
                log: Vec::new(),
                step_ms: 50,
            }
        }

        fn feed(&mut self, me: bool, others: bool, n: usize) -> usize {
            self.feed_level(me, others, LOUD, n)
        }

        fn feed_level(&mut self, me: bool, others: bool, mic_rms: f32, n: usize) -> usize {
            for _ in 0..n {
                let input = WindowInput {
                    me_vad: me,
                    others_vad: others,
                    mic_rms,
                    ms: self.step_ms,
                };
                for decision in self.guard.on_window(input) {
                    self.log.push((self.window, decision));
                }
                self.window += 1;
            }
            self.window
        }

        fn kinds(&self) -> Vec<K> {
            self.log.iter().map(|(_, d)| k(*d)).collect()
        }

        fn kinds_since(&self, from: usize) -> Vec<K> {
            self.log[from..].iter().map(|(_, d)| k(*d)).collect()
        }

        fn at(&self, kind: K) -> Option<usize> {
            self.log
                .iter()
                .find(|(_, d)| k(*d) == kind)
                .map(|(w, _)| *w)
        }

        fn nudges(&self) -> Vec<Nudge> {
            self.log
                .iter()
                .filter_map(|(_, d)| match d {
                    GuardDecision::Nudge(n) => Some(*n),
                    _ => None,
                })
                .collect()
        }

        /// They talk 2 s, stop; you start 0.5 s after they really stopped
        /// and talk briefly, then stay quiet. One quick jump-in.
        fn jump_in(&mut self) {
            self.feed(false, true, 40);
            self.feed(false, false, 2);
            self.feed(true, false, 4);
            self.feed(false, false, 10);
        }
    }

    /// Mutes the user: overlap from window 10 on until the mute.
    fn muted_driver() -> Driver {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 21);
        assert!(d.guard.is_muted());
        d
    }

    #[test]
    fn overlap_nudges_once_after_hangover() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 15);
        assert_eq!(d.kinds(), vec![K::Overlap]);
        assert_eq!(d.at(K::Overlap), Some(18));
        assert_eq!(d.guard.interruptions(), 1);
    }

    #[test]
    fn overlap_for_one_second_mutes() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 30);
        assert_eq!(d.at(K::Mute), Some(30));
        assert!(d.guard.is_muted());
    }

    #[test]
    fn overlap_of_950ms_does_not_mute() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 19);
        d.feed(true, false, 40);
        assert_eq!(d.at(K::Mute), None);
    }

    #[test]
    fn they_stopping_mid_overlap_is_a_cut_off() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 10);
        d.feed(true, false, 3);
        d.feed(true, true, 40);
        assert_eq!(d.kinds(), vec![K::Overlap, K::CutOff]);
        // Their VAD fell at window 20 (1000 ms), so they really stopped at
        // 600 ms; you started at 500 ms.
        let cut = d.nudges()[1];
        assert_eq!(cut.ms, 100);
        assert_eq!(cut.recent, 1);
        assert_eq!(d.guard.interruptions(), 1);
    }

    #[test]
    fn mute_not_allowed_never_mutes() {
        let mut d = Driver::new(false);
        d.feed(false, true, 10);
        d.feed(true, true, 60);
        assert_eq!(d.kinds(), vec![K::Overlap]);
        assert!(!d.guard.is_muted());
    }

    #[test]
    fn unmutes_after_one_second_of_real_silence() {
        let mut d = muted_driver();
        let quiet_from = d.window;
        d.feed(false, false, 11);
        assert_eq!(d.at(K::Unmute), None);
        d.feed(false, false, 1);
        assert_eq!(d.at(K::Unmute), Some(quiet_from + 11));
        assert!(!d.guard.is_muted());
    }

    #[test]
    fn mute_is_capped_at_30_seconds() {
        let mut d = muted_driver();
        let muted_at = d.at(K::Mute).unwrap_or_default();
        d.feed(false, true, 700);
        assert_eq!(d.at(K::Unmute), Some(muted_at + 600));
    }

    #[test]
    fn quick_jump_in_650ms_nudges_with_the_gap() {
        let mut d = Driver::new(true);
        d.feed(false, true, 40);
        d.feed(false, false, 5);
        d.feed(true, false, 10);
        assert_eq!(d.kinds(), vec![K::JumpIn]);
        assert_eq!(d.at(K::JumpIn), Some(45));
        assert_eq!(d.nudges()[0].ms, 650);
        assert_eq!(d.nudges()[0].recent, 1);
    }

    #[test]
    fn jump_in_750ms_is_fine() {
        let mut d = Driver::new(true);
        d.feed(false, true, 40);
        d.feed(false, false, 7);
        d.feed(true, false, 10);
        assert!(d.kinds().is_empty());
    }

    #[test]
    fn start_during_hangover_is_jump_in_not_overlap() {
        let mut d = Driver::new(true);
        d.feed(false, true, 38);
        d.feed(true, true, 2);
        d.feed(true, false, 60);
        assert_eq!(d.kinds(), vec![K::JumpIn]);
        assert_eq!(d.nudges()[0].ms, 0);
    }

    #[test]
    fn single_quick_jump_in_never_mutes() {
        let mut d = Driver::new(true);
        d.feed(false, true, 40);
        d.feed(false, false, 2);
        d.feed(true, false, 4);
        d.feed(true, true, 60);
        assert_eq!(d.kinds(), vec![K::JumpIn]);
    }

    #[test]
    fn brief_mic_gap_does_not_renudge_or_reset_the_timer() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 14);
        d.feed(false, true, 4);
        d.feed(true, true, 10);
        assert_eq!(d.kinds(), vec![K::Overlap, K::Mute]);
        assert_eq!(d.at(K::Mute), Some(30));
    }

    #[test]
    fn quiet_mic_is_ignored() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed_level(true, true, 0.01, 60);
        assert!(d.kinds().is_empty());
    }

    #[test]
    fn interruptions_in_five_minutes_are_counted() {
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        let recent: Vec<u32> = d.nudges().iter().map(|n| n.recent).collect();
        assert_eq!(recent, vec![1, 2]);
    }

    #[test]
    fn third_interruption_in_five_minutes_starts_listen_mode() {
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        let before = d.log.len();
        d.jump_in();
        assert_eq!(d.kinds_since(before), vec![K::JumpIn, K::ListenOn]);
        assert_eq!(d.nudges()[2].recent, 3);
    }

    #[test]
    fn listen_mode_never_mutes_a_quick_reply() {
        // A quick answer after they stop may be a reply to their question.
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        d.jump_in();
        let before = d.log.len();
        d.jump_in();
        assert_eq!(d.kinds_since(before), vec![K::JumpIn]);
        assert!(!d.guard.is_muted());
    }

    #[test]
    fn a_comment_over_them_is_an_interjection() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 8);
        d.feed(false, true, 40);
        assert_eq!(d.kinds(), vec![K::Overlap, K::Interjection]);
        assert_eq!(d.at(K::Interjection), Some(23));
        assert_eq!(d.nudges()[1].ms, 400);
    }

    #[test]
    fn each_yeah_over_them_is_its_own_nudge() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        for _ in 0..2 {
            d.feed(true, true, 6);
            d.feed(false, true, 20);
        }
        assert_eq!(
            d.kinds(),
            vec![K::Overlap, K::Interjection, K::Overlap, K::Interjection]
        );
        assert_eq!(d.guard.interruptions(), 2);
        assert_eq!(d.nudges()[2].recent, 2);
    }

    #[test]
    fn a_long_talk_over_that_stops_is_not_an_interjection() {
        let mut d = Driver::new(false);
        d.feed(false, true, 10);
        d.feed(true, true, 40);
        d.feed(false, true, 20);
        assert_eq!(d.kinds(), vec![K::Overlap]);
    }

    #[test]
    fn listen_mode_mutes_any_overlap_immediately() {
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        d.jump_in();
        d.feed(false, false, 60);
        let before = d.log.len();
        d.feed(false, true, 10);
        d.feed(true, true, 10);
        assert_eq!(d.kinds_since(before), vec![K::Overlap, K::Mute]);
    }

    #[test]
    fn listen_mode_ends_after_a_minute() {
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        d.jump_in();
        let started = d.at(K::ListenOn).unwrap_or_default();
        d.feed(false, false, 1300);
        assert_eq!(d.at(K::ListenOff), Some(started + 1200));
    }

    #[test]
    fn listen_mode_without_mute_still_alerts() {
        let mut d = Driver::new(false);
        d.jump_in();
        d.jump_in();
        d.jump_in();
        assert_eq!(
            d.kinds(),
            vec![K::JumpIn, K::JumpIn, K::JumpIn, K::ListenOn]
        );
    }

    #[test]
    fn old_interruptions_drop_out_of_the_five_minutes() {
        let mut d = Driver::new(true);
        d.jump_in();
        d.jump_in();
        d.feed(false, false, 6000);
        d.jump_in();
        assert_eq!(d.at(K::ListenOn), None);
        assert_eq!(d.nudges()[2].recent, 1);
    }

    #[test]
    fn disable_while_muted_unmutes() {
        let mut d = muted_driver();
        let count = d.guard.interruptions();
        assert_eq!(d.guard.reset(), Some(GuardDecision::Unmute));
        assert!(!d.guard.is_muted());
        assert_eq!(d.guard.interruptions(), count);
        assert_eq!(d.guard.reset(), None);

        let before = d.log.len();
        d.feed(false, true, 10);
        d.feed(true, true, 10);
        assert_eq!(d.kinds_since(before), vec![K::Overlap]);
    }

    #[test]
    fn failed_mute_resumes_nudging_and_never_mutes_again() {
        let mut d = muted_driver();
        d.guard.mute_unavailable();
        assert!(!d.guard.is_muted());

        let before = d.log.len();
        d.feed(false, true, 10);
        d.feed(false, false, 2);
        d.feed(true, false, 5);
        d.feed(false, false, 10);
        d.feed(false, true, 10);
        d.feed(true, true, 60);
        // Third interruption: listen mode starts, but the mic is never muted.
        assert_eq!(
            d.kinds_since(before),
            vec![K::JumpIn, K::Overlap, K::ListenOn]
        );
    }

    #[test]
    fn rms_of_constant_signal() {
        assert!((rms(&[0.5; 10]) - 0.5).abs() < 1e-6);
        assert!(rms(&[]).abs() < f32::EPSILON);
    }

    #[test]
    fn built_in_speakers_are_loudspeakers() {
        assert!(is_loudspeaker(*b"bltn", "MacBook Pro Speakers"));
    }

    #[test]
    fn built_in_headphone_jack_is_not() {
        assert!(!is_loudspeaker(*b"bltn", "External Headphones"));
    }

    #[test]
    fn display_and_airplay_outputs_are_loudspeakers() {
        assert!(is_loudspeaker(*b"hdmi", "LG TV"));
        assert!(is_loudspeaker(*b"dprt", "DELL U2723QE"));
        assert!(is_loudspeaker(*b"airp", "Living Room"));
    }

    #[test]
    fn bluetooth_and_usb_outputs_are_not() {
        assert!(!is_loudspeaker(*b"blue", "AirPods Pro"));
        assert!(!is_loudspeaker(*b"usb ", "Jabra Evolve2"));
    }

    #[test]
    fn mute_delay_is_configurable() {
        let config = GuardConfig {
            mute_after_ms: 2000,
            ..GuardConfig::default()
        };
        let mut d = Driver::with_config(true, config);
        d.feed(false, true, 10);
        d.feed(true, true, 60);
        assert_eq!(d.at(K::Mute), Some(50));
    }

    #[test]
    fn listen_mode_can_be_turned_off() {
        let config = GuardConfig {
            listen_mode: false,
            ..GuardConfig::default()
        };
        let mut d = Driver::with_config(true, config);
        for _ in 0..5 {
            d.jump_in();
        }
        assert_eq!(d.at(K::ListenOn), None);
    }

    #[test]
    fn listen_mode_threshold_is_configurable() {
        let config = GuardConfig {
            listen_after: 2,
            ..GuardConfig::default()
        };
        let mut d = Driver::with_config(true, config);
        d.jump_in();
        d.jump_in();
        assert!(d.at(K::ListenOn).is_some());
    }

    #[test]
    fn timing_follows_the_real_step_length() {
        // The pipeline feeds 30 ms VAD frames. They stop at 900 ms (VAD
        // falls), so really at 500 ms; you start at 1170 ms: 670 ms later.
        let mut d = Driver::new(true);
        d.step_ms = 30;
        d.feed(false, true, 30);
        d.feed(false, false, 9);
        d.feed(true, false, 5);
        assert_eq!(d.kinds(), vec![K::JumpIn]);
        assert_eq!(d.nudges()[0].ms, 670);

        // Starting at 1200 ms (700 ms after) is fine.
        let mut d = Driver::new(true);
        d.step_ms = 30;
        d.feed(false, true, 30);
        d.feed(false, false, 10);
        d.feed(true, false, 5);
        assert!(d.kinds().is_empty());
    }
}
