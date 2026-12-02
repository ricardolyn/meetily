# Interrupt guard: nudge, then mute — design

## Why

The user talks over other people and jumps in the moment they stop, so others
don't get room to speak. They want Meetily to step in automatically during a
call: warn them first, and mute them if they keep talking over someone.

## Behaviour (decided with the user)

- **Talking over someone** (the user starts speaking while another participant
  is speaking): an immediate nudge — a short soft tone and a red flash on the
  recording controls. If the overlap is still going after **2 s**, the user's
  microphone is muted.
- **Unmute**: once the other participant has been quiet for **1 s**. While
  muted, Meetily can't hear the user either, so unmuting follows the other
  side, not the user.
- **Jumping in fast** (the user starts speaking less than **0.7 s** after the
  other side stopped): nudge only, never a mute.
- **Switch**: an on/off toggle next to the Coach button, remembered between
  calls; it shows how many interruptions were counted during this call.
- **Headphones**: needed for reliable results. Without them the other side's
  voice leaks into the mic and looks like the user talking over them.
  *(Builder call)* When the output device at recording start is the Mac's
  built-in speakers (CoreAudio transport type `BUILT_IN` on the default output
  device and a name without "headphone", or a display/HDMI/AirPlay output —
  i.e. sound comes out of a loudspeaker), the guard runs **nudge-only** — it never mutes — and the toggle says
  "Nudge only: no headphones". Any other output (wired, Bluetooth, USB) gets
  full nudge-then-mute.

## Goals / non-goals / anti-goals

- Goal: catch overlaps and fast jump-ins in real time with any call app (Zoom,
  Meet, Teams…) and make the user stop.
- Non-goal: making the call app show the user as muted; per-app integrations;
  tuning UI for the thresholds (constants for now).
- Anti-goals (failure even if it "works"):
  - leaving the user's microphone muted after recording stops, after the app
    quits or crashes, or after the switch is turned off;
  - muting on ordinary short overlaps ("mm-hm", a laugh) — only a sustained 2 s
    overlap mutes;
  - degrading transcription (the transcription VAD settings stay unchanged).

## Approaches considered

1. **Mute the Mac's input device via CoreAudio** — chosen. Works with any call
   app, no extra permission. The call app doesn't show "muted"; the user is
   simply silent. Meetily's own transcript of the user is lost while muted.
2. **Send the call app's mute shortcut** (⌘⇧A Zoom, ⌘D Meet) — rejected: per
   app, needs Accessibility permission, and the mute state can't be read, so
   an "unmute" could leave the user muted.
3. **`osascript` "set volume input volume 0"** — rejected as the primary
   mechanism: spawns a process per toggle (slow) and only scales volume. Its
   idea survives as the fallback below (volume scalar to 0 via CoreAudio).

## Design

### Detection (Rust, `audio/pipeline.rs` + new `audio/interrupt_guard.rs`)

- Reuse the per-channel VAD processors that already run on every 50 ms mixed
  window (`run()` → `run_vad_for_channel` for mic and system). Their redemption
  is 400 ms, which is fast enough; no second detector. Expose a read-only
  `is_speaking()` on `ContinuousVadProcessor` (`in_speech`).
- New pure state machine `InterruptGuard` (no Tauri, no CoreAudio, unit
  tested). Each window it gets `(me_speaking, others_speaking, mic_rms)` and
  returns zero or more decisions: `Nudge { kind: Overlap | QuickJumpIn }`,
  `Mute`, `Unmute`. Time is counted in windows (audio time, 50 ms each), not
  wall clock, so tests are deterministic.
- Rules:
  - "me speaking" = mic VAD in speech **and** mic window RMS above a floor
    (start at −35 dBFS on the pipeline's normalised mic signal; constant).
    This only filters faint noise; it is *not* the leak guard — the mic is
    normalised upstream, so leakage can't be told apart by level. Leakage is
    handled by the headphones rule above.
  - *(Builder call)* Thresholds mean real time since the other person stopped.
    The VAD reports speech for 400 ms (its redemption) after real silence, so
    the guard subtracts that hangover: "others stopped" is the window where the
    others' VAD went quiet minus 400 ms. Concretely: quick jump-in = my speech
    starts while others' VAD is still in its hangover or < 0.7 s after real
    stop → `Nudge(QuickJumpIn)` (not `Overlap`); unmute after 1 s of real
    silence (= 0.6 s after the VAD goes quiet). An overlap is my speech
    starting while others' VAD is in speech and not in hangover — the guard
    can't see hangover from the VAD alone, so `ContinuousVadProcessor` also
    exposes the time of its last speech-positive frame.
  - Overlap starts on the window where me-speaking rises while others are
    speaking → one `Nudge(Overlap)`. If both stay speaking for 2 s → `Mute`.
  - Me-speaking rises while others are silent but others stopped < 0.7 s ago →
    one `Nudge(QuickJumpIn)`.
  - When muted: `Unmute` after others have been silent for 1 s. Also a safety
    cap: `Unmute` after 30 s muted regardless.
  - Pause/resume no longer exists (removed in 6ee7267), so window-counted
    timers can't freeze mid-recording.
  - One nudge per rising edge of my speech (no repeated beeps in one overlap).
  - Only active when system audio is captured (otherwise there are no
    "others"); disabled otherwise.
- The pipeline has no `AppHandle`; it sends decisions over an unbounded
  channel to an async task (spawned where the pipeline is created in
  `recording_manager.rs`) that owns the `AppHandle` and the muter.
- The guard is enabled/disabled at runtime via an `Arc<AtomicBool>` read every
  window, so the toggle works mid-call. Turning it off while muted unmutes.

### Muting (new `audio/mic_mute.rs`, macOS only)

- Target: the input device Meetily is recording from (the call app normally
  uses the same default mic; the toggle tooltip names the device).
- Prefer `kAudioDevicePropertyMute` (input scope) via `cidre::core_audio`
  (already a dependency). If the device has no settable mute, fall back to
  setting the input volume scalar to 0 and restoring the previous value.
- *(Builder call)* If the device is already muted (by the user, in macOS or
  hardware) when a `Mute` comes, do nothing and don't record state, so an
  `Unmute` never un-mutes a mic the user muted themselves. Same for the volume
  fallback when the volume is already 0.
- Muting state is written to a small file in the app data dir
  (`mic_mute_state.json`: device UID, method, previous volume) before muting
  and removed after unmuting.
- Restore points: on `Unmute`, when recording stops (any path, including
  auto-stop), when the switch is turned off, on app quit, and **on app
  launch** if `mic_mute_state.json` exists (crash recovery).
- If muting fails (no permission, device gone), log it, skip the mute, keep
  nudging, and surface a one-time toast.
- Non-macOS: the muter is a no-op; nudges still work.

### Nudge (frontend)

- Backend emits `interrupt-guard` events: `{ type: "nudge", kind }`,
  `{ type: "muted" }`, `{ type: "unmuted" }`, plus a running `count`.
- The tone: played by the frontend with Web Audio (short, quiet ~880 Hz sine,
  ~150 ms). It goes to the output device, so it's heard in headphones; call
  apps don't transmit output audio. Meetily's system capture may record it;
  it's not speech, so the system VAD shouldn't fire.
- Recording controls: new `InterruptGuardButton` next to `CoachPill`
  (`components/RecordingControls/`): toggle on/off, count badge, red flash on
  nudge, "Muted — let them finish" state while muted. The floating side panel
  mirrors the muted state if cheap.
- Setting persisted in the existing app store (`services/appStore.ts`) and
  passed to the backend via a new command `set_interrupt_guard_enabled`
  (applies immediately, also read at recording start).

### Tests

- `InterruptGuard` unit tests (pure): overlap → nudge; 2 s overlap → mute;
  1.95 s → no mute; unmute after 1 s of others' silence; 30 s cap; quick
  jump-in at 0.65 s → nudge, 0.75 s → nothing; no mute on jump-in; one nudge
  per edge; quiet mic below floor ignored; disabled guard emits nothing;
  disabling while muted emits `Unmute`.
- Mute-state file: write/read/remove round trip and launch recovery reading a
  leftover file (pure parts only). CoreAudio calls verified manually.
- Run via the scratchpad harness crate (`#[path]`), as for the coach tests.

## Left to the builder

- Exact cidre API calls for mute / volume scalar.
- How the output transport type is read (cidre `System` default output +
  `DeviceTransportType`, as in `device_detection.rs`).
- RMS floor tuning; whether to gate on `in_speech` start vs. a short debounce.
- Visual details of the button and flash.
