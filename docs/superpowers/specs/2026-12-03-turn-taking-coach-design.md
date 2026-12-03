# Turn-taking coach: faster mute, listen mode, centre-screen alerts — design

## Why

On a real call the interrupt guard beeped and counted but never muted: the
manager stopped talking the moment the user cut in, so there was never a
2 s overlap. The manager had to ask the user to wait and listen. A bare
counter on a pill gave no reason and no guidance. The user wants it to
coach them during the call, look at the *pattern* (speaking too often),
mute faster, and show a big alert in the middle of the screen when muted.

## Behaviour (agreed in conversation)

- **Faster mute**: talking over someone mutes after **1 s** (was 2 s).
- **Cut-off**: user starts while the other person talks and they stop
  within the overlap (they yielded) → "You cut them off (0.8s)". Counts as
  the same interruption as the overlap nudge, no extra beep, no mute by
  itself.
- **Comments over them** ("yeah yeah", "right"): a short utterance while
  they keep talking beeps like any talk-over and is labelled "Hold the
  comments"; each one counts toward escalation.
- **Escalation over 5 minutes** (interruptions = overlap/cut-off/comment or
  quick jump-in):
  - 1st: amber nudge (beep + centre alert with the reason).
  - 2nd in 5 min: amber alert says "2 interruptions in 5 min".
  - 3rd in 5 min: **Listen mode for 60 s** starting at that interruption:
    talking while they are still talking mutes immediately (until they have
    been quiet 1 s). A quick reply after they stop is **never** muted (it
    may answer their question); it gets a "Wait a beat" alert instead. Red
    centre bar "LISTEN MODE — let them finish".
- **Speaking too much** (coaching tips, amber centre alert when they first
  apply): you've had the floor ≥ 60 s ("Check in with them"), ≥ 120 s
  stronger; your share of talk ≥ 60 % after 3 min ("Ask them something").
- **Positive**: replying ≥ 0.7 s after they finished a turn of ≥ 5 s →
  "Nice — you let them finish" (tab only, no centre alert).
- **Centre-screen alert**: transparent, click-through, always-on-top
  window in the middle of the screen. Red and persistent while muted / in
  listen mode; amber for ~2.5 s on a nudge or a new tip. On speakers
  (nudge-only) it says once at the start: "Not muting: you're on
  speakers — use headphones".
- **Turn-taking tab** (side panel, inline and floating): who is talking and
  for how long, when you last spoke, the current tip, talk share, nudges in
  the last 5 min, listen-mode countdown, and the recent nudges with times
  and reasons. The pill's count opens it.

- **Settings** (Settings ▸ Recording): mute on/off and delay (0.5–2 s),
  listen mode on/off and threshold (2–5 in 5 min), floor tip (30 s–2 min or
  never), talk-share tip (50–80 %), sounds for nudges and for mute, centre
  alert on/off. Distinct sounds: Tink talk-over, Morse jump-in, Sosumi
  listen mode, Funk muted, Pop unmuted.

## Approach (chosen: rules in Rust)

All rules run in the Rust audio path, per 50 ms window, as pure, unit-tested
code; the UI only renders snapshots. Rejected: rules in the frontend (no
test setup there), LLM coaching (seconds of latency).

## Design

- `audio/interrupt_guard/detector.rs` (pure): overlap mute 1000 ms; new
  `NudgeKind::CutOff`; decisions carry details —
  `GuardDecision::Nudge(Nudge { kind, ms, recent })` (`ms`: gap for a
  jump-in, overlap for a cut-off; `recent`: interruptions in the last
  5 min), `Mute`, `Unmute`, `ListenMode(bool)`; `NudgeKind::Interjection`.
  `GuardConfig { mute_after_ms, listen_mode, listen_after }`. Escalation
  window 300 s, listen mode 60 s. Listen mode never mutes when mute isn't
  allowed (speakers): it still alerts.
- `audio/interrupt_guard/turn_coach.rs` (pure): talk time per side, turns,
  floor time, time since you spoke, events from guard decisions, tip
  selection with priorities (listen mode > nudge in last 8 s > floor ≥ 60 s
  > share ≥ 60 % after 180 s > nice in last 5 s). Produces a serialisable
  `CoachSnapshot` with a `tip_id` that changes when a new tip starts.
- `mod.rs`: `GuardTap` feeds both every window (the coach runs even when
  the guard switch is off; the guard then does nothing); snapshot sent every
  10 windows (500 ms) and right after any decision; emitted as
  `turn-coach`. Overlay window `guard-overlay` built at session start,
  closed at session end.
- Frontend: `/guard-overlay` page (standalone, transparent), Turn-taking tab
  in `SidePanel`, pill count opens it.

## Risks / limits

- macOS full-screen Spaces may not show the always-on-top window above a
  full-screen call app; works with windowed call apps.
- Talk times come from VAD (include the 400 ms tail).
