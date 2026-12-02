// Decides, window by window, when the user is talking over someone or
// jumping in too fast. Pure (no Tauri, no CoreAudio) so it is unit-testable.
//
// Input comes from the per-channel VADs, which keep reporting speech for
// HANGOVER_MS after real silence; every "others stopped" time is corrected
// for that, so the thresholds below are real time.

/// Length of one pipeline mixing window, in ms.
pub const WINDOW_MS: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeKind {
    Overlap,
    QuickJumpIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardDecision {
    Nudge(NudgeKind),
    Mute,
    Unmute,
}

/// What the VADs and the mic level say about one window.
#[derive(Debug, Clone, Copy)]
pub struct WindowInput {
    pub me_vad: bool,
    pub others_vad: bool,
    pub mic_rms: f32,
}

/// The VADs keep reporting speech this long after real silence.
const HANGOVER_MS: u64 = 400;
/// Starting to speak sooner than this after others really stopped is a
/// quick jump-in.
const QUICK_JUMP_IN_MS: u64 = 700;
/// Talking over someone for this long mutes the mic.
const OVERLAP_MUTE_MS: u64 = 2000;
/// Others quiet this long (real time) ends a mute.
const UNMUTE_SILENCE_MS: u64 = 1000;
/// Never keep the mic muted longer than this.
const MAX_MUTE_MS: u64 = 30_000;
/// Mic VAD gaps shorter than this are pauses inside one utterance.
const MIC_GAP_MS: u64 = 300;
/// −35 dBFS: quieter mic windows don't start an utterance.
const MIC_FLOOR_RMS: f32 = 0.0178;

const WINDOW: u64 = WINDOW_MS as u64;

/// Where the user's current utterance stands. Each utterance yields at
/// most one nudge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Utterance {
    /// Not speaking (or not loud enough yet).
    Idle,
    /// Started while others' VAD was on; it may only be their hangover.
    Pending { start: u64 },
    /// Confirmed talking over someone.
    Overlapping { overlap_ms: u64 },
    /// Already judged; nothing more happens until it ends.
    Settled,
}

pub struct InterruptGuard {
    mute_allowed: bool,
    /// Start time of the current window, in ms of audio.
    now: u64,
    utterance: Utterance,
    me_quiet_ms: u64,
    others_was_speaking: bool,
    /// Time of the window where others' VAD last went quiet.
    others_fell_at: Option<u64>,
    others_quiet_ms: u64,
    /// How long the mic has been muted, when it is.
    muted_ms: Option<u64>,
    interruptions: u32,
}

impl InterruptGuard {
    pub fn new(mute_allowed: bool) -> Self {
        Self {
            mute_allowed,
            now: 0,
            utterance: Utterance::Idle,
            me_quiet_ms: MIC_GAP_MS,
            others_was_speaking: false,
            others_fell_at: None,
            others_quiet_ms: 0,
            muted_ms: None,
            interruptions: 0,
        }
    }

    /// Process one window and return what should happen now.
    pub fn on_window(&mut self, input: WindowInput) -> Vec<GuardDecision> {
        let others_fell = self.others_was_speaking && !input.others_vad;
        self.track_others(input.others_vad, others_fell);

        let mut decisions = Vec::new();
        if self.muted_ms.is_some() {
            decisions.extend(self.while_muted());
        } else {
            self.track_me(input);
            let loud = input.me_vad && input.mic_rms >= MIC_FLOOR_RMS;
            decisions.extend(self.judge_utterance(loud, input.others_vad, others_fell));
        }
        self.now += WINDOW;
        decisions
    }

    /// Forget everything except the count; unmute if muted. Used when the
    /// guard is switched off.
    pub fn reset(&mut self) -> Option<GuardDecision> {
        let was_muted = self.muted_ms.is_some();
        *self = Self {
            interruptions: self.interruptions,
            now: self.now,
            ..Self::new(self.mute_allowed)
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

    /// Nudges given so far.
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
            self.others_quiet_ms + WINDOW
        };
        self.others_was_speaking = others_vad;
    }

    fn while_muted(&mut self) -> Option<GuardDecision> {
        let muted_ms = self.muted_ms.map_or(WINDOW, |ms| ms + WINDOW);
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

    fn track_me(&mut self, input: WindowInput) {
        if input.me_vad {
            self.me_quiet_ms = 0;
        } else {
            self.me_quiet_ms += WINDOW;
            if self.me_quiet_ms >= MIC_GAP_MS {
                self.utterance = Utterance::Idle;
            }
        }
    }

    fn judge_utterance(
        &mut self,
        loud: bool,
        others_vad: bool,
        others_fell: bool,
    ) -> Option<GuardDecision> {
        match self.utterance {
            Utterance::Idle if loud => self.start_utterance(others_vad),
            Utterance::Idle => None,
            Utterance::Pending { start } => self.judge_pending(start, others_vad, others_fell),
            Utterance::Overlapping { overlap_ms } => self.judge_overlap(overlap_ms, others_vad),
            Utterance::Settled => None,
        }
    }

    fn start_utterance(&mut self, others_vad: bool) -> Option<GuardDecision> {
        if others_vad {
            self.utterance = Utterance::Pending { start: self.now };
            return None;
        }
        self.utterance = Utterance::Settled;
        let real_stop = self.others_fell_at?.saturating_sub(HANGOVER_MS);
        if self.now - real_stop < QUICK_JUMP_IN_MS {
            return Some(self.nudge(NudgeKind::QuickJumpIn));
        }
        None
    }

    fn judge_pending(
        &mut self,
        start: u64,
        others_vad: bool,
        others_fell: bool,
    ) -> Option<GuardDecision> {
        // Their VAD fell less than HANGOVER_MS after we started, so they had
        // really stopped before we did: a jump-in, not an overlap.
        if others_fell {
            self.utterance = Utterance::Settled;
            return Some(self.nudge(NudgeKind::QuickJumpIn));
        }
        if others_vad && self.now - start >= HANGOVER_MS {
            self.utterance = Utterance::Overlapping {
                overlap_ms: self.now - start,
            };
            return Some(self.nudge(NudgeKind::Overlap));
        }
        None
    }

    fn judge_overlap(&mut self, overlap_ms: u64, others_vad: bool) -> Option<GuardDecision> {
        if !others_vad {
            self.utterance = Utterance::Settled;
            return None;
        }
        let overlap_ms = overlap_ms + WINDOW;
        if overlap_ms < OVERLAP_MUTE_MS {
            self.utterance = Utterance::Overlapping { overlap_ms };
            return None;
        }
        self.utterance = Utterance::Settled;
        if !self.mute_allowed {
            return None;
        }
        self.muted_ms = Some(0);
        Some(GuardDecision::Mute)
    }

    fn nudge(&mut self, kind: NudgeKind) -> GuardDecision {
        self.interruptions += 1;
        GuardDecision::Nudge(kind)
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

    /// Drives a guard window by window and records each decision with the
    /// index of the window that produced it.
    struct Driver {
        guard: InterruptGuard,
        window: usize,
        log: Vec<(usize, GuardDecision)>,
    }

    impl Driver {
        fn new(mute_allowed: bool) -> Self {
            Self {
                guard: InterruptGuard::new(mute_allowed),
                window: 0,
                log: Vec::new(),
            }
        }

        /// Feed `n` identical windows; returns the window index after them.
        fn feed(&mut self, me: bool, others: bool, n: usize) -> usize {
            self.feed_level(me, others, LOUD, n)
        }

        fn feed_level(&mut self, me: bool, others: bool, mic_rms: f32, n: usize) -> usize {
            for _ in 0..n {
                let input = WindowInput {
                    me_vad: me,
                    others_vad: others,
                    mic_rms,
                };
                for decision in self.guard.on_window(input) {
                    self.log.push((self.window, decision));
                }
                self.window += 1;
            }
            self.window
        }

        fn decisions(&self) -> Vec<GuardDecision> {
            self.log.iter().map(|(_, d)| *d).collect()
        }

        fn at(&self, decision: GuardDecision) -> Option<usize> {
            self.log
                .iter()
                .find(|(_, d)| *d == decision)
                .map(|(w, _)| *w)
        }
    }

    /// Others talk, then go quiet from window `fall` on (VAD falls there, so
    /// they really stopped 8 windows = 400 ms earlier). Returns `fall`.
    fn others_talk_then_stop(d: &mut Driver) -> usize {
        d.feed(false, true, 40);
        d.window
    }

    /// Mutes the user: overlap from window 10 on until the mute.
    fn muted_driver() -> Driver {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 41);
        assert!(d.guard.is_muted());
        d
    }

    #[test]
    fn overlap_nudges_once_after_hangover() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 20);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::Overlap)]
        );
        assert_eq!(d.at(GuardDecision::Nudge(NudgeKind::Overlap)), Some(18));
        assert_eq!(d.guard.interruptions(), 1);
    }

    #[test]
    fn overlap_for_two_seconds_mutes() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 45);
        assert_eq!(d.at(GuardDecision::Mute), Some(50));
        assert!(d.guard.is_muted());
    }

    #[test]
    fn overlap_of_1950ms_does_not_mute() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 39);
        d.feed(true, false, 40);
        assert_eq!(d.at(GuardDecision::Mute), None);
    }

    #[test]
    fn mute_not_allowed_never_mutes() {
        let mut d = Driver::new(false);
        d.feed(false, true, 10);
        d.feed(true, true, 60);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::Overlap)]
        );
        assert!(!d.guard.is_muted());
    }

    #[test]
    fn unmutes_after_one_second_of_real_silence() {
        let mut d = muted_driver();
        let quiet_from = d.window;
        d.feed(false, false, 11);
        assert_eq!(d.at(GuardDecision::Unmute), None);
        d.feed(false, false, 1);
        assert_eq!(d.at(GuardDecision::Unmute), Some(quiet_from + 11));
        assert!(!d.guard.is_muted());
    }

    #[test]
    fn mute_is_capped_at_30_seconds() {
        let mut d = muted_driver();
        let muted_at = d.at(GuardDecision::Mute).unwrap_or_default();
        d.feed(false, true, 700);
        assert_eq!(d.at(GuardDecision::Unmute), Some(muted_at + 600));
    }

    #[test]
    fn quick_jump_in_650ms_nudges() {
        let mut d = Driver::new(true);
        let fall = others_talk_then_stop(&mut d);
        // Real stop at fall - 8; speaking at real stop + 13 windows = 650 ms.
        d.feed(false, false, 5);
        d.feed(true, false, 10);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::QuickJumpIn)]
        );
        assert_eq!(
            d.at(GuardDecision::Nudge(NudgeKind::QuickJumpIn)),
            Some(fall + 5)
        );
    }

    #[test]
    fn jump_in_750ms_is_fine() {
        let mut d = Driver::new(true);
        others_talk_then_stop(&mut d);
        d.feed(false, false, 7);
        d.feed(true, false, 10);
        assert!(d.decisions().is_empty());
    }

    #[test]
    fn start_during_hangover_is_jump_in_not_overlap() {
        let mut d = Driver::new(true);
        d.feed(false, true, 38);
        d.feed(true, true, 2);
        d.feed(true, false, 60);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::QuickJumpIn)]
        );
    }

    #[test]
    fn quick_jump_in_never_mutes() {
        let mut d = Driver::new(true);
        others_talk_then_stop(&mut d);
        d.feed(false, false, 2);
        d.feed(true, false, 4);
        d.feed(true, true, 60);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::QuickJumpIn)]
        );
    }

    #[test]
    fn brief_mic_gap_does_not_renudge() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 20);
        d.feed(false, true, 4);
        d.feed(true, true, 20);
        let nudges = d
            .decisions()
            .into_iter()
            .filter(|x| matches!(x, GuardDecision::Nudge(_)))
            .count();
        assert_eq!(nudges, 1);
        assert_eq!(d.at(GuardDecision::Mute), Some(50));
    }

    #[test]
    fn overlap_ending_before_two_seconds_never_mutes() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed(true, true, 20);
        d.feed(true, false, 3);
        d.feed(true, true, 40);
        assert_eq!(
            d.decisions(),
            vec![GuardDecision::Nudge(NudgeKind::Overlap)]
        );
    }

    #[test]
    fn quiet_mic_is_ignored() {
        let mut d = Driver::new(true);
        d.feed(false, true, 10);
        d.feed_level(true, true, 0.01, 60);
        assert!(d.decisions().is_empty());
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
        assert_eq!(d.log[before..].len(), 1);
        assert_eq!(d.log[before].1, GuardDecision::Nudge(NudgeKind::Overlap));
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
        let after: Vec<GuardDecision> = d.log[before..].iter().map(|(_, x)| *x).collect();
        assert_eq!(
            after,
            vec![
                GuardDecision::Nudge(NudgeKind::QuickJumpIn),
                GuardDecision::Nudge(NudgeKind::Overlap),
            ]
        );
    }
}
