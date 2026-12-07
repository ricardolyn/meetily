// Live turn-taking coaching: talk time, who has the floor, and the one tip
// that matters right now. Pure (no Tauri) so every rule is unit-tested.
// Fed every pipeline window with both VADs and the guard's decisions.

use super::detector::{GuardDecision, Nudge, NudgeKind};

/// The user's coaching settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoachConfig {
    /// Holding the floor this long gets a "check in with them" tip.
    pub floor_warn_secs: u64,
    /// Doing more than this share of the talking gets a tip (after 3 min).
    pub share_warn_pct: u8,
}

impl Default for CoachConfig {
    fn default() -> Self {
        Self {
            floor_warn_secs: 60,
            share_warn_pct: 60,
        }
    }
}

/// Who is talking in this window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaking {
    Nobody,
    Me,
    Them,
    Both,
}

/// The coaching message to show now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Tip {
    Muted,
    ListenMode { left_ms: u64 },
    TalkedOver,
    CutOff { ms: u32 },
    Interjection { ms: u32, recent: u32 },
    JumpedIn { gap_ms: u32, recent: u32 },
    Floor { secs: u64, strong: bool },
    TalkShare { pct: u8 },
    Nice,
}

/// Something that happened, for the history list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachEvent {
    pub at_ms: u64,
    pub kind: EventKind,
    pub ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    TalkedOver,
    CutOff,
    Interjection,
    JumpedIn,
    Muted,
    ListenMode,
}

/// Everything the UI shows, sent a few times a second.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachSnapshot {
    pub elapsed_ms: u64,
    pub speaking: Speaking,
    /// How long `speaking` has been the case.
    pub speaking_ms: u64,
    pub since_you_spoke_ms: Option<u64>,
    /// How long you've held the floor, while you hold it.
    pub your_floor_ms: Option<u64>,
    pub your_talk_ms: u64,
    pub their_talk_ms: u64,
    /// Your share of the talking, once there has been 30 s of it.
    pub your_share_pct: Option<u8>,
    pub interruptions: u32,
    pub recent_interruptions: u32,
    pub listen_mode_left_ms: Option<u64>,
    pub muted: bool,
    pub mute_allowed: bool,
    pub tip: Option<Tip>,
    /// Changes whenever a new tip starts, so the UI can flash it once.
    pub tip_id: u32,
    /// Newest first.
    pub events: Vec<CoachEvent>,
}

/// The VADs keep reporting speech this long after real silence.
const HANGOVER_MS: u64 = 400;
/// Them talking this long takes the floor back from you.
const FLOOR_TAKEN_MS: u64 = 1000;
/// A nudge stays the tip this long.
const NUDGE_TIP_MS: u64 = 8000;
/// Praise stays the tip this long.
const NICE_TIP_MS: u64 = 5000;
/// Praise needs them to have talked at least this long...
const NICE_MIN_THEIR_TURN_MS: u64 = 5000;
/// ...and you to wait at least this long after they stopped.
const NICE_MIN_GAP_MS: u64 = 700;
/// Talk share is shown once there has been this much talk.
const SHARE_MIN_TALK_MS: u64 = 30_000;
/// The talk-share tip waits this long into the call.
const SHARE_TIP_AFTER_MS: u64 = 180_000;
/// Gap that separates your utterances.
const ME_GAP_MS: u64 = 300;
const LISTEN_MODE_MS: u64 = 60_000;
const HISTORY: usize = 8;

/// Identifies one occurrence of a tip, so a new one gets a new `tip_id`.
type TipKey = (u8, u64);

pub struct TurnCoach {
    config: CoachConfig,
    mute_allowed: bool,
    now: u64,
    /// Length of the current step, in ms.
    step: u64,
    speaking: Speaking,
    speaking_since: u64,
    your_talk_ms: u64,
    their_talk_ms: u64,
    me_quiet_ms: u64,
    last_me_end: Option<u64>,
    floor_start: Option<u64>,
    them_run_ms: u64,
    them_fell_at: Option<u64>,
    their_last_turn_ms: u64,
    nice_at: Option<u64>,
    interruptions: u32,
    recent_interruptions: u32,
    /// The latest nudge: when, the tip it gives, and its sequence number.
    last_nudge: Option<(u64, Tip, u64)>,
    nudge_seq: u64,
    events: std::collections::VecDeque<CoachEvent>,
    listen_since: Option<u64>,
    muted: bool,
    tip_key: Option<TipKey>,
    tip_id: u32,
}

impl TurnCoach {
    pub fn new(config: CoachConfig, mute_allowed: bool) -> Self {
        Self {
            config,
            mute_allowed,
            now: 0,
            step: 0,
            speaking: Speaking::Nobody,
            speaking_since: 0,
            your_talk_ms: 0,
            their_talk_ms: 0,
            me_quiet_ms: ME_GAP_MS,
            last_me_end: None,
            floor_start: None,
            them_run_ms: 0,
            them_fell_at: None,
            their_last_turn_ms: 0,
            nice_at: None,
            interruptions: 0,
            recent_interruptions: 0,
            last_nudge: None,
            nudge_seq: 0,
            events: std::collections::VecDeque::new(),
            listen_since: None,
            muted: false,
            tip_key: None,
            tip_id: 0,
        }
    }

    /// One step (a VAD frame of `ms`): both VADs and the guard's decisions.
    pub fn on_window(&mut self, me: bool, them: bool, decisions: &[GuardDecision], ms: u64) {
        self.step = ms;
        for decision in decisions {
            self.on_decision(*decision);
        }
        self.track_speaking(me, them);
        self.track_them(them);
        self.track_me(me, them);
        self.now += self.step;
    }

    pub fn set_mute_allowed(&mut self, allowed: bool) {
        self.mute_allowed = allowed;
    }

    /// The current state, with a new `tip_id` if a new tip started.
    pub fn snapshot(&mut self) -> CoachSnapshot {
        let current = self.current_tip();
        let key = current.map(|(_, key)| key);
        if key != self.tip_key {
            if key.is_some() {
                self.tip_id += 1;
            }
            self.tip_key = key;
        }
        let total = self.your_talk_ms + self.their_talk_ms;
        CoachSnapshot {
            elapsed_ms: self.now,
            speaking: self.speaking,
            speaking_ms: self.now - self.speaking_since,
            since_you_spoke_ms: self.last_me_end.map(|end| self.now - end),
            your_floor_ms: self.floor_ms(),
            your_talk_ms: self.your_talk_ms,
            their_talk_ms: self.their_talk_ms,
            your_share_pct: (total >= SHARE_MIN_TALK_MS).then(|| self.share_pct(total)),
            interruptions: self.interruptions,
            recent_interruptions: self.recent_interruptions,
            listen_mode_left_ms: self.listen_left_ms(),
            muted: self.muted,
            mute_allowed: self.mute_allowed,
            tip: current.map(|(tip, _)| tip),
            tip_id: self.tip_id,
            events: self.events.iter().copied().collect(),
        }
    }

    fn on_decision(&mut self, decision: GuardDecision) {
        match decision {
            GuardDecision::Nudge(nudge) => self.on_nudge(nudge),
            GuardDecision::Mute => {
                self.muted = true;
                self.record(EventKind::Muted, 0);
            }
            GuardDecision::Unmute => self.muted = false,
            GuardDecision::ListenMode(true) => {
                self.listen_since = Some(self.now);
                self.record(EventKind::ListenMode, 0);
            }
            GuardDecision::ListenMode(false) => self.listen_since = None,
        }
    }

    fn on_nudge(&mut self, nudge: Nudge) {
        self.recent_interruptions = nudge.recent;
        let (kind, tip) = match nudge.kind {
            NudgeKind::Overlap => (EventKind::TalkedOver, Tip::TalkedOver),
            NudgeKind::QuickJumpIn => (
                EventKind::JumpedIn,
                Tip::JumpedIn {
                    gap_ms: nudge.ms,
                    recent: nudge.recent,
                },
            ),
            NudgeKind::CutOff => (EventKind::CutOff, Tip::CutOff { ms: nudge.ms }),
            NudgeKind::Interjection => (
                EventKind::Interjection,
                Tip::Interjection {
                    ms: nudge.ms,
                    recent: nudge.recent,
                },
            ),
        };
        match nudge.kind {
            NudgeKind::Overlap | NudgeKind::QuickJumpIn => {
                self.interruptions += 1;
                self.record(kind, nudge.ms);
            }
            // Follow-ups explain the talk-over they come after.
            NudgeKind::CutOff | NudgeKind::Interjection => self.refine(kind, nudge.ms),
        }
        self.nudge_seq += 1;
        self.last_nudge = Some((self.now, tip, self.nudge_seq));
    }

    fn record(&mut self, kind: EventKind, ms: u32) {
        self.events.push_front(CoachEvent {
            at_ms: self.now,
            kind,
            ms,
        });
        self.events.truncate(HISTORY);
    }

    fn refine(&mut self, kind: EventKind, ms: u32) {
        match self.events.front_mut() {
            Some(event) if event.kind == EventKind::TalkedOver => {
                event.kind = kind;
                event.ms = ms;
            }
            _ => self.record(kind, ms),
        }
    }

    fn track_speaking(&mut self, me: bool, them: bool) {
        let speaking = match (me, them) {
            (false, false) => Speaking::Nobody,
            (true, false) => Speaking::Me,
            (false, true) => Speaking::Them,
            (true, true) => Speaking::Both,
        };
        if speaking != self.speaking {
            self.speaking = speaking;
            self.speaking_since = self.now;
        }
        if me {
            self.your_talk_ms += self.step;
        }
        if them {
            self.their_talk_ms += self.step;
        }
    }

    fn track_them(&mut self, them: bool) {
        if them {
            self.them_run_ms += self.step;
            if self.them_run_ms >= FLOOR_TAKEN_MS {
                self.floor_start = None;
            }
            return;
        }
        if self.them_run_ms > 0 {
            self.them_fell_at = Some(self.now);
            self.their_last_turn_ms = self.them_run_ms;
        }
        self.them_run_ms = 0;
    }

    fn track_me(&mut self, me: bool, them: bool) {
        if !me {
            self.me_quiet_ms += self.step;
            return;
        }
        if self.me_quiet_ms >= ME_GAP_MS && !them && self.waited_after_their_turn() {
            self.nice_at = Some(self.now);
        }
        self.me_quiet_ms = 0;
        self.last_me_end = Some(self.now + self.step);
        if self.floor_start.is_none() {
            self.floor_start = Some(self.now);
        }
    }

    /// They had a real turn and you left a beat after it before replying.
    fn waited_after_their_turn(&self) -> bool {
        let Some(fell_at) = self.them_fell_at else {
            return false;
        };
        let gap = self.now - fell_at.saturating_sub(HANGOVER_MS);
        self.their_last_turn_ms >= NICE_MIN_THEIR_TURN_MS && gap >= NICE_MIN_GAP_MS
    }

    fn floor_ms(&self) -> Option<u64> {
        self.floor_start.map(|start| self.now - start)
    }

    fn share_pct(&self, total: u64) -> u8 {
        u8::try_from(self.your_talk_ms * 100 / total).unwrap_or(100)
    }

    fn listen_left_ms(&self) -> Option<u64> {
        self.listen_since
            .map(|since| (since + LISTEN_MODE_MS).saturating_sub(self.now))
    }

    /// The tip that matters most right now, most important first.
    fn current_tip(&self) -> Option<(Tip, TipKey)> {
        if self.muted {
            return Some((Tip::Muted, (1, 0)));
        }
        if let (Some(left_ms), Some(since)) = (self.listen_left_ms(), self.listen_since) {
            return Some((Tip::ListenMode { left_ms }, (2, since)));
        }
        if let Some((at, tip, seq)) = self.last_nudge {
            if self.now - at <= NUDGE_TIP_MS {
                return Some((tip, (3, seq)));
            }
        }
        let warn_ms = self.config.floor_warn_secs * 1000;
        if let Some(floor) = self.floor_ms().filter(|&ms| warn_ms > 0 && ms >= warn_ms) {
            let strong = floor >= 2 * warn_ms;
            let tip = Tip::Floor {
                secs: floor / 1000,
                strong,
            };
            return Some((tip, (4, u64::from(strong))));
        }
        let total = self.your_talk_ms + self.their_talk_ms;
        if self.now >= SHARE_TIP_AFTER_MS && total >= SHARE_MIN_TALK_MS {
            let pct = self.share_pct(total);
            if pct >= self.config.share_warn_pct {
                return Some((Tip::TalkShare { pct }, (5, 0)));
            }
        }
        if let Some(at) = self.nice_at.filter(|&at| self.now - at <= NICE_TIP_MS) {
            return Some((Tip::Nice, (6, at)));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coach() -> TurnCoach {
        TurnCoach::new(CoachConfig::default(), true)
    }

    fn feed(c: &mut TurnCoach, me: bool, them: bool, n: usize) {
        for _ in 0..n {
            c.on_window(me, them, &[], 50);
        }
    }

    fn decide(c: &mut TurnCoach, decision: GuardDecision) {
        c.on_window(false, false, &[decision], 50);
    }

    fn nudge(kind: NudgeKind, ms: u32, recent: u32) -> GuardDecision {
        GuardDecision::Nudge(Nudge { kind, ms, recent })
    }

    #[test]
    fn counts_talk_time_for_each_side() {
        let mut c = coach();
        feed(&mut c, true, false, 20);
        feed(&mut c, false, true, 60);
        let s = c.snapshot();
        assert_eq!(s.your_talk_ms, 1000);
        assert_eq!(s.their_talk_ms, 3000);
        assert_eq!(s.your_share_pct, None, "under 30 s of talk");
        assert_eq!(s.elapsed_ms, 4000);
    }

    #[test]
    fn share_appears_after_thirty_seconds_of_talk() {
        let mut c = coach();
        feed(&mut c, true, false, 200);
        feed(&mut c, false, true, 400);
        assert_eq!(c.snapshot().your_share_pct, Some(33));
    }

    #[test]
    fn reports_who_is_speaking_and_for_how_long() {
        let mut c = coach();
        feed(&mut c, true, false, 10);
        feed(&mut c, false, true, 30);
        let s = c.snapshot();
        assert_eq!(s.speaking, Speaking::Them);
        assert_eq!(s.speaking_ms, 1500);
        assert_eq!(s.since_you_spoke_ms, Some(1500));
    }

    #[test]
    fn holding_the_floor_a_minute_gets_a_tip() {
        let mut c = coach();
        feed(&mut c, false, true, 40);
        feed(&mut c, true, false, 1199);
        assert_eq!(c.snapshot().tip, None);
        feed(&mut c, true, false, 1);
        assert_eq!(
            c.snapshot().tip,
            Some(Tip::Floor {
                secs: 60,
                strong: false
            })
        );
        feed(&mut c, true, false, 1200);
        assert_eq!(
            c.snapshot().tip,
            Some(Tip::Floor {
                secs: 120,
                strong: true
            })
        );
    }

    #[test]
    fn a_short_mhm_from_them_does_not_end_your_floor() {
        let mut c = coach();
        feed(&mut c, true, false, 600);
        feed(&mut c, false, true, 18);
        feed(&mut c, true, false, 600);
        assert!(matches!(c.snapshot().tip, Some(Tip::Floor { .. })));
    }

    #[test]
    fn them_talking_a_second_ends_your_floor() {
        let mut c = coach();
        feed(&mut c, true, false, 1300);
        feed(&mut c, false, true, 20);
        let s = c.snapshot();
        assert_eq!(s.your_floor_ms, None);
        assert_eq!(s.tip, None);
    }

    #[test]
    fn doing_most_of_the_talking_gets_a_tip_after_three_minutes() {
        let mut c = coach();
        for _ in 0..8 {
            feed(&mut c, true, false, 400);
            feed(&mut c, false, true, 100);
        }
        feed(&mut c, true, false, 10);
        assert_eq!(c.snapshot().tip, Some(Tip::TalkShare { pct: 80 }));
    }

    #[test]
    fn a_jump_in_is_the_tip_for_eight_seconds() {
        let mut c = coach();
        decide(&mut c, nudge(NudgeKind::QuickJumpIn, 300, 1));
        assert_eq!(
            c.snapshot().tip,
            Some(Tip::JumpedIn {
                gap_ms: 300,
                recent: 1
            })
        );
        feed(&mut c, false, false, 159);
        assert!(c.snapshot().tip.is_some());
        feed(&mut c, false, false, 1);
        assert_eq!(c.snapshot().tip, None);
    }

    #[test]
    fn a_cut_off_refines_the_talk_over_it_follows() {
        let mut c = coach();
        decide(&mut c, nudge(NudgeKind::Overlap, 0, 1));
        assert_eq!(c.snapshot().tip, Some(Tip::TalkedOver));
        decide(&mut c, nudge(NudgeKind::CutOff, 300, 1));
        let s = c.snapshot();
        assert_eq!(s.tip, Some(Tip::CutOff { ms: 300 }));
        assert_eq!(s.events.len(), 1);
        assert_eq!(s.events[0].kind, EventKind::CutOff);
        assert_eq!(s.events[0].ms, 300);
    }

    #[test]
    fn interjections_carry_how_many_in_five_minutes() {
        let mut c = coach();
        decide(&mut c, nudge(NudgeKind::Overlap, 0, 2));
        decide(&mut c, nudge(NudgeKind::Interjection, 400, 2));
        assert_eq!(
            c.snapshot().tip,
            Some(Tip::Interjection { ms: 400, recent: 2 })
        );
        assert_eq!(c.snapshot().recent_interruptions, 2);
    }

    #[test]
    fn muted_beats_every_other_tip() {
        let mut c = coach();
        decide(&mut c, nudge(NudgeKind::Overlap, 0, 3));
        decide(&mut c, GuardDecision::ListenMode(true));
        decide(&mut c, GuardDecision::Mute);
        let s = c.snapshot();
        assert_eq!(s.tip, Some(Tip::Muted));
        assert!(s.muted);
        decide(&mut c, GuardDecision::Unmute);
        assert!(matches!(c.snapshot().tip, Some(Tip::ListenMode { .. })));
    }

    #[test]
    fn listen_mode_counts_down_and_ends() {
        let mut c = coach();
        decide(&mut c, GuardDecision::ListenMode(true));
        feed(&mut c, false, false, 199);
        let s = c.snapshot();
        assert_eq!(s.listen_mode_left_ms, Some(50_000));
        assert_eq!(s.tip, Some(Tip::ListenMode { left_ms: 50_000 }));
        decide(&mut c, GuardDecision::ListenMode(false));
        assert_eq!(c.snapshot().listen_mode_left_ms, None);
    }

    #[test]
    fn letting_them_finish_gets_praise() {
        let mut c = coach();
        feed(&mut c, false, true, 120);
        feed(&mut c, false, false, 20);
        feed(&mut c, true, false, 2);
        assert_eq!(c.snapshot().tip, Some(Tip::Nice));
        feed(&mut c, true, false, 100);
        assert_eq!(c.snapshot().tip, None, "praise fades after 5 s");
    }

    #[test]
    fn no_praise_after_a_short_remark_from_them() {
        let mut c = coach();
        feed(&mut c, false, true, 40);
        feed(&mut c, false, false, 20);
        feed(&mut c, true, false, 2);
        assert_eq!(c.snapshot().tip, None);
    }

    #[test]
    fn tip_id_changes_with_each_new_tip_only() {
        let mut c = coach();
        decide(&mut c, nudge(NudgeKind::QuickJumpIn, 300, 1));
        let first = c.snapshot().tip_id;
        feed(&mut c, false, false, 10);
        assert_eq!(c.snapshot().tip_id, first);
        decide(&mut c, nudge(NudgeKind::QuickJumpIn, 200, 2));
        assert_ne!(c.snapshot().tip_id, first);
    }

    #[test]
    fn history_is_newest_first_and_capped() {
        let mut c = coach();
        for i in 0..12 {
            decide(&mut c, nudge(NudgeKind::QuickJumpIn, i, 1));
        }
        let s = c.snapshot();
        assert_eq!(s.events.len(), 8);
        assert_eq!(s.events[0].ms, 11);
        assert_eq!(s.interruptions, 12);
    }

    #[test]
    fn mute_not_allowed_is_reported() {
        let mut c = TurnCoach::new(CoachConfig::default(), false);
        assert!(!c.snapshot().mute_allowed);
        c.set_mute_allowed(true);
        assert!(c.snapshot().mute_allowed);
    }

    #[test]
    fn no_praise_for_a_reply_half_a_second_after_them() {
        let mut c = coach();
        feed(&mut c, false, true, 120);
        feed(&mut c, false, false, 2);
        feed(&mut c, true, false, 2);
        assert_eq!(c.snapshot().tip, None);
    }
}
