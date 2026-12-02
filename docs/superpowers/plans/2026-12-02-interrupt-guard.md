# Interrupt Guard Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** During a recording, nudge the user when they talk over someone or jump in too fast, and mute their mic if they keep talking over someone for 2 s.

**Architecture:** A pure, window-driven state machine (`InterruptGuard`) is fed every 50 ms by the existing per-channel VADs in `AudioPipeline::run`. Its decisions go over a channel to an async task holding the `AppHandle`, which mutes/unmutes the input device through CoreAudio (with a crash-recovery state file) and emits `interrupt-guard` events. A recording-bar pill toggles the guard, plays the tone, flashes and shows the count.

**Tech Stack:** Rust (Tauri 2, tokio, cidre CoreAudio, serde), Next.js/React/TypeScript, tauri-plugin-store.

**Spec:** `docs/superpowers/specs/2026-12-02-interrupt-guard-design.md`

## Global Constraints

- Thresholds (constants, not settings): overlap→mute **2000 ms**; unmute after **1000 ms** of real silence from others; quick jump-in < **700 ms** after real stop; VAD hangover subtracted **400 ms** (pipeline redemption, `pipeline.rs` `redemption_time`); mute cap **30 000 ms**; mic floor **−35 dBFS** (RMS 0.0178); window **50 ms**.
- Transcription VAD settings unchanged.
- Never leave the mic muted: restore on Unmute, recording stop (all paths go through `recording_commands::stop_recording`, incl. silence watchdog), toggle off, `RunEvent::Exit`, and app launch if the state file exists.
- Never un-mute a mic the user muted: if already muted (or volume already 0), do nothing and write no state.
- Loudspeaker output at recording start ⇒ nudge-only (no mute). Loudspeaker = default output transport `BUILT_IN` whose name has no "headphone" (case-insensitive), or transport `DISPLAY_PORT`, `HDMI`, `AIRPLAY`.
- Guard inactive when no system audio is captured (`system_audio_enabled == false`).
- Non-macOS: muter is a no-op returning "not supported"; nudges still work.
- Event name `interrupt-guard`; command `set_interrupt_guard_enabled`; store key `interruptGuardEnabled` (default `true`); state file `mic_mute_state.json` in app data dir.
- Local Mac cannot compile the app (cidre needs full Xcode). Pure modules are tested in a scratchpad harness crate via `#[path]`; full compile is verified by CI (`gh workflow run build-macos.yml -R ricardolyn/meetily --ref feat/projects -f sign-build=false`).
- User rules: no `rm -rf` (use `trash`); commit trailer lines from the session; one logical change per commit; branch `feat/projects` (not main).

## Review Focus

1. **Mic VAD flicker inside one utterance** (VAD goes false/true within a sentence) — must not produce a second nudge or restart the 2 s mute timer from zero mid-overlap. Test `brief_mic_gap_does_not_renudge` in Task 1.
2. **Others stop during my overlap before 2 s** — no mute; and a later overlap in the same utterance must not mute either. Test `overlap_ending_before_two_seconds_never_mutes` in Task 1.
3. **Toggle turned off while muted** — immediate Unmute, and no further decisions while disabled. Test `disable_while_muted_unmutes` in Task 1.
4. **Recording stops while muted / app crashes while muted** — mic restored at stop and at next launch. Test `leftover_state_file_is_recovered` in Task 2; manual check in Task 6.
5. **Mute call fails** (device gone, no mute and no volume control) — no state file left, nudges continue, one toast. Test `failed_mute_leaves_no_state` in Task 2.

---

### Task 0: Restore the scratchpad Rust toolchain and harness

The scratchpad toolchain proxies are broken. Reinstall and create the harness.

- [ ] **Step 1:** `S=<scratchpad>; curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | RUSTUP_HOME=$S/rustup CARGO_HOME=$S/cargo sh -s -- -y --no-modify-path --profile minimal -c clippy -c rustfmt`. Expected: `$S/cargo/bin/cargo --version` prints a version.
- [ ] **Step 2:** Create `$S/guard-pure-tests` (lib crate, edition 2021, deps `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, dev-dep `tempfile = "3"`). `src/lib.rs`:
  ```rust
  #[path = "/Users/ricardosilva/repositories/meetily/frontend/src-tauri/src/audio/interrupt_guard/detector.rs"]
  pub mod detector;
  #[path = "/Users/ricardosilva/repositories/meetily/frontend/src-tauri/src/audio/interrupt_guard/mute_state.rs"]
  pub mod mute_state;
  ```
  Not committed (scratchpad only).

### Task 1: Pure detector `InterruptGuard`

**Files:**
- Create: `frontend/src-tauri/src/audio/interrupt_guard/detector.rs` (no Tauri/CoreAudio/log imports — must compile in the harness; tests inline `#[cfg(test)]`)

**Interfaces — Produces:**
```rust
pub const WINDOW_MS: u32 = 50;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NudgeKind { Overlap, QuickJumpIn }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardDecision { Nudge(NudgeKind), Mute, Unmute }
#[derive(Debug, Clone, Copy)]
pub struct WindowInput { pub me_vad: bool, pub others_vad: bool, pub mic_rms: f32 }
pub struct InterruptGuard { /* private */ }
impl InterruptGuard {
    pub fn new(mute_allowed: bool) -> Self;
    pub fn on_window(&mut self, input: WindowInput) -> Vec<GuardDecision>;
    /// Called when disabled: returns Some(Unmute) if muted, clears all state.
    pub fn reset(&mut self) -> Option<GuardDecision>;
    pub fn is_muted(&self) -> bool;
    pub fn interruptions(&self) -> u32; // nudges emitted so far
}
pub fn rms(samples: &[f32]) -> f32;
```

**Algorithm (the part the signature doesn't determine).** `now` advances `WINDOW_MS` per call. Constants per Global Constraints (`HANGOVER_MS = 400`).
- *My utterance* starts on the first window where `me_vad && mic_rms >= FLOOR` after `me_vad` has been false for ≥ 300 ms (`MIC_GAP_MS`; shorter gaps are the same utterance — Review Focus 1). It ends when `me_vad` has been false ≥ 300 ms. Each utterance yields at most one nudge.
- Track `others_fell_at` = `now` of the window where `others_vad` went true→false; real stop = `others_fell_at - HANGOVER_MS`.
- At utterance start `e`:
  - if `!others_vad`: if `e - (others_fell_at - HANGOVER_MS) < 700` → `Nudge(QuickJumpIn)`.
  - if `others_vad`: mark *pending*. Then, while pending: if `others_vad` falls at `t` with `t - HANGOVER_MS <= e` → `Nudge(QuickJumpIn)`, clear pending; else once `now - e >= HANGOVER_MS` with others still in VAD → `Nudge(Overlap)`, utterance becomes *overlapping*.
- Overlapping utterance: `overlap_ms` accumulates while `others_vad` is true (my short VAD gaps < 300 ms don't reset it); if `others_vad` goes false, the utterance stops being overlapping for good (Review Focus 2). When `overlap_ms >= 2000` and `mute_allowed` → `Mute` (counted from `e`, the pending 400 ms included).
- Muted: `Unmute` when `others_vad` has been false for `1000 - HANGOVER_MS = 600 ms`, or after 30 000 ms muted. After Unmute, the current utterance is over (next speech is a new utterance).

- [ ] **Step 1: Write failing tests** in `detector.rs` (helper `feed(g, me, others, n_windows) -> Vec<GuardDecision>` with `mic_rms = 0.1`):
  - `overlap_nudges_once_after_hangover`: others 40 windows true; me starts at window 10 → exactly one `Nudge(Overlap)`, emitted at window 18 (10 + 400/50).
  - `overlap_for_two_seconds_mutes`: both true 40 windows from my start → `Mute` at window index start+40, `is_muted()`.
  - `overlap_of_1950ms_does_not_mute`: both true 39 windows then others false → no `Mute`.
  - `mute_not_allowed_never_mutes`: `new(false)`, 3 s overlap → only the nudge.
  - `unmutes_after_one_second_of_real_silence`: after mute, others false → `Unmute` after exactly 12 windows (600 ms), not 11.
  - `mute_is_capped_at_30_seconds`: after mute, others stay true → `Unmute` at 600 windows.
  - `quick_jump_in_650ms_nudges`: others true then false at window w (real stop w−8); me starts so that gap = 650 ms → `Nudge(QuickJumpIn)`.
  - `jump_in_750ms_is_fine`: gap 750 ms → no decisions.
  - `start_during_hangover_is_jump_in_not_overlap`: me starts 2 windows before others' VAD falls → `Nudge(QuickJumpIn)`, never `Overlap`/`Mute`.
  - `quick_jump_in_never_mutes`: jump-in then others resume talking 3 s with me talking → only the one jump-in nudge.
  - `brief_mic_gap_does_not_renudge` (Review Focus 1): overlap, me false for 4 windows (200 ms) mid-way, total overlap 2 s → one nudge, `Mute` still at 2 s from start.
  - `overlap_ending_before_two_seconds_never_mutes` (Review Focus 2): overlap 1 s, others false 3 windows, others true again 2 s, me talking throughout → no `Mute`.
  - `quiet_mic_is_ignored`: `mic_rms = 0.01` with others talking → nothing.
  - `disable_while_muted_unmutes` (Review Focus 3): mute, then `reset()` → `Some(Unmute)`, `!is_muted()`, `interruptions()` unchanged; `reset()` again → `None`; a following overlap yields a fresh nudge.
  - `rms_of_constant_signal`: `rms(&[0.5; 10]) == 0.5`, `rms(&[]) == 0.0`.
- [ ] **Step 2:** Run `cd $S/guard-pure-tests && cargo test detector` → fails (no items).
- [ ] **Step 3:** Implement per the algorithm. Keep each fn ≤ 100 lines; use an enum for utterance state (`Idle | Pending{start} | Overlapping{start, overlap_ms} | Clear`), not booleans.
- [ ] **Step 4:** `cargo test detector` → all pass; `cargo clippy --all-targets -- -D warnings` clean. Mutation check: flip `<` to `<=` in the 700 ms check and in the unmute check; confirm a test fails each time; revert.
- [ ] **Step 5:** Commit `feat(interrupt-guard): detect talking over others and quick jump-ins` (detector.rs only; it's not in the module tree yet — Task 3 wires `mod`).

### Task 2: Mute-state file and CoreAudio muter

**Files:**
- Create: `frontend/src-tauri/src/audio/interrupt_guard/mute_state.rs` (pure, harness-tested)
- Create: `frontend/src-tauri/src/audio/interrupt_guard/mic_mute.rs` (CoreAudio, `#[cfg(target_os = "macos")]` impl + non-mac stubs)

**Interfaces — Produces:**
```rust
// mute_state.rs
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum MuteRecord { MuteProperty { device_uid: String }, Volume { device_uid: String, previous: f32 } }
pub const STATE_FILE: &str = "mic_mute_state.json";
pub fn save(dir: &Path, record: &MuteRecord) -> Result<(), String>;   // write tmp + rename
pub fn load(dir: &Path) -> Result<Option<MuteRecord>, String>;        // missing file = Ok(None); corrupt = Err
pub fn clear(dir: &Path) -> Result<(), String>;                       // missing file = Ok
pub enum MuteOutcome { Muted(MuteRecord), AlreadyMuted, Unsupported(String) }
/// Persist a successful mute before it counts. Unsupported → Err(msg), no file;
/// AlreadyMuted → Ok(None), no file; Muted + save error → Err (caller restores the mic).
pub fn persist_mute(outcome: MuteOutcome, dir: &Path) -> Result<Option<MuteRecord>, String>;
// mic_mute.rs (uses mute_state::{MuteRecord, MuteOutcome})
pub fn mute_input(device_name: &str) -> MuteOutcome;
pub fn restore(record: &MuteRecord) -> Result<(), String>;
pub fn output_is_loudspeaker() -> bool;  // per Global Constraints; false on error / non-mac
```

- [ ] **Step 1: Failing tests** in `mute_state.rs` (tempdir): `round_trip_mute_property`, `round_trip_volume_keeps_previous` (0.62), `load_missing_is_none`, `load_corrupt_is_err` (file `"{"`; error names the path), `clear_missing_is_ok`, `leftover_state_file_is_recovered` (Review Focus 4: save, then a fresh `load` returns the record and `clear` removes the file), `failed_mute_leaves_no_state` (Review Focus 5: `persist_mute(Unsupported(..))` → `Err`, no file; `AlreadyMuted` → `Ok(None)`, no file; `Muted` into a dir that is a regular file → `Err` naming the path; `Muted` into a tempdir → `Ok(Some)`, file exists).
- [ ] **Step 2:** `cargo test mute_state` fails; implement; passes; clippy clean.
- [ ] **Step 3: Implement `mic_mute.rs`** with `cidre::core_audio` (see `audio/system_detector.rs` for `PropSelector`/`PropScope` usage and `device_detection.rs:239-270` for `System` + `DeviceTransportType`). Find the input device whose name equals `device_name` (fall back to the default input device if the name isn't found, log which). Mute: if the device has a settable input-scope `DEVICE_MUTE` (element main) → if already 1 return `AlreadyMuted`, else set 1 → `Muted(MuteProperty)`. Else if input-scope `VOLUME_SCALAR` is settable → if already 0 `AlreadyMuted`, else store previous, set 0 → `Muted(Volume)`. Else `Unsupported("…no mute or volume control…")`. `restore` finds the device by UID and sets mute 0 / previous volume; error string names the device UID. If a cidre selector constant is missing in rev `a9587fa`, build the `PropSelector` from the FourCC (`'mute'`, `'volm'`) and note it in a one-line comment.
- [ ] **Step 4:** Commit `feat(interrupt-guard): mute the mic via CoreAudio with a recovery file`.

### Task 3: Runtime, pipeline wiring, lifecycle, command

**Files:**
- Create: `frontend/src-tauri/src/audio/interrupt_guard/mod.rs`
- Modify: `frontend/src-tauri/src/audio/mod.rs` (add `pub mod interrupt_guard;`)
- Modify: `frontend/src-tauri/src/audio/vad.rs` (add `pub fn is_speaking(&self) -> bool { self.in_speech }`)
- Modify: `frontend/src-tauri/src/audio/pipeline.rs` (`AudioPipeline` field `guard_tap: Option<GuardTap>`; `AudioPipelineManager::start` new last param `guard_tap: Option<GuardTap>`, set like `recording_sender_for_mixed`; in `run()` after the two `run_vad_for_channel` calls: `if let (Some(tap), Some(sys)) = (&mut self.guard_tap, &self.vad_processor_system) { tap.on_window(self.vad_processor_mic.is_speaking(), sys.is_speaking(), &mic_window); }`)
- Modify: `frontend/src-tauri/src/audio/recording_manager.rs` (`start_recording` new last param `guard_tap: Option<GuardTap>`, passed through at line ~109)
- Modify: `frontend/src-tauri/src/audio/recording_commands.rs` (both `.start_recording(` call sites ~327, ~523: build tap with `interrupt_guard::start_session(app.clone(), mic_name, system_device.is_some())`; in `stop_recording` right after streams stop: `interrupt_guard::end_session(&app)`)
- Modify: `frontend/src-tauri/src/lib.rs` (register `audio::interrupt_guard::set_interrupt_guard_enabled`; in `.setup` call `audio::interrupt_guard::recover_on_launch(app.handle())`; in `RunEvent::Exit` call `audio::interrupt_guard::end_session(app_handle)`)

**Interfaces — Consumes:** Task 1 `InterruptGuard`, `GuardDecision`, `NudgeKind`, `WindowInput`, `rms`; Task 2 `mute_state::{MuteRecord, MuteOutcome, persist_mute, load, clear}`, `mic_mute::{mute_input, restore, output_is_loudspeaker}`.
**Produces:**
```rust
pub struct GuardTap { /* InterruptGuard + UnboundedSender<GuardDecision> */ }
impl GuardTap { pub fn on_window(&mut self, me_vad: bool, others_vad: bool, mic_window: &[f32]); }
pub fn start_session<R: Runtime>(app: AppHandle<R>, mic_device_name: String, system_audio: bool) -> Option<GuardTap>; // None when !system_audio
pub fn end_session<R: Runtime>(app: &AppHandle<R>);      // restore mic if muted, clear file; idempotent
pub fn recover_on_launch<R: Runtime>(app: &AppHandle<R>); // restore + clear leftover file; log outcome
#[tauri::command] pub fn set_interrupt_guard_enabled(enabled: bool);
// Event payload on "interrupt-guard" (serde, tag = "type", snake_case):
// { type: "started", mute_allowed: bool, device: String }
// { type: "nudge", kind: NudgeKind, count: u32 }
// { type: "muted", count: u32 } | { type: "unmuted" } | { type: "mute_failed", message: String }
```
- `ENABLED: AtomicBool` (static, default `true`) read each window in `on_window`; when false and the guard is muted → `reset()` decision is sent; when false otherwise → no-op.
- Decision task (spawned in `start_session` via `tauri::async_runtime::spawn`): `Nudge` → emit; `Mute` → `mic_mute::mute_input`; then `persist_mute(outcome, app_data_dir)`: `Ok(Some(rec))` → store in `static ACTIVE: Mutex<Option<MuteRecord>>`, emit `muted`; `Ok(None)` → log only; `Err(msg)` → if the outcome was `Muted(rec)`, `restore(&rec)` immediately (never muted without a recovery file); emit `mute_failed` once per session. `Unmute` → take `ACTIVE`, `restore`, `clear`, emit `unmuted`.
- `mute_allowed = !mic_mute::output_is_loudspeaker()` at `start_session`; log it and emit `started`.

- [ ] **Step 1:** Implement `mod.rs` and the wiring listed above (Tauri-bound; covered by CI compile and Task 6).
- [ ] **Step 2:** Harness `cargo test` still green (detector + mute_state unchanged).
- [ ] **Step 3:** `rg -n "start_recording\(" frontend/src-tauri/src` — every call of `RecordingManager::start_recording` / `AudioPipelineManager::start` passes the new argument (other callers pass `None`). `rg -n "fn stop_recording|silence" frontend/src-tauri/src/audio/recording_commands.rs` — confirm the silence watchdog calls `stop_recording` (so `end_session` covers auto-stop).
- [ ] **Step 4:** Commit `feat(interrupt-guard): run the guard during recording and restore the mic`.

### Task 4: Frontend pill, tone and toggle

**Files:**
- Create: `frontend/src/services/interruptGuardService.ts`
- Create: `frontend/src/components/RecordingControls/InterruptGuardPill.tsx`
- Modify: `frontend/src/app/page.tsx:312-316` (render `<InterruptGuardPill isRecording={recordingState.isRecording} />` after `CoachPill`)

**Interfaces — Consumes:** Task 3 event payloads and command.
**Produces:**
```ts
export type GuardEvent =
  | { type: 'started'; mute_allowed: boolean; device: string }
  | { type: 'nudge'; kind: 'overlap' | 'quick_jump_in'; count: number }
  | { type: 'muted'; count: number } | { type: 'unmuted' }
  | { type: 'mute_failed'; message: string };
export const interruptGuardService: {
  loadEnabled(): Promise<boolean>;            // store key interruptGuardEnabled, default true
  setEnabled(enabled: boolean): Promise<void>; // save + invoke('set_interrupt_guard_enabled', { enabled })
  listen(cb: (e: GuardEvent) => void): Promise<() => void>;
  playTone(): void;                            // Web Audio sine 880 Hz, 150 ms, gain 0.08 with 10 ms ramps; reuse one AudioContext
};
```
- Pill (style like `CoachPill`, icon `Hand` from lucide-react): hidden when not recording. On mount: `loadEnabled` → `setEnabled(value)` so the backend matches the store even before recording. Label "Let others talk" + count badge when > 0. States: off (grey); on (green outline); `mute_allowed === false` → title "Nudge only: no headphones" and label suffix "· nudge"; nudge → `playTone()` and a red ring for 600 ms; muted → red fill, label "Muted — let them finish" until `unmuted`; `mute_failed` → `toast.error(message)` once (sonner, as elsewhere). `started` resets count. Title tooltip names `device`.
- [ ] **Step 1:** Implement both files and the page change.
- [ ] **Step 2:** `cd frontend && pnpm exec tsc --noEmit` → no new errors in these files; `pnpm run lint` → no new warnings in these files.
- [ ] **Step 3:** Commit `feat(interrupt-guard): recording-bar toggle with tone and mute status`.

### Task 5: CI build

- [ ] **Step 1:** Push `feat/projects`; `gh workflow run build-macos.yml -R ricardolyn/meetily --ref feat/projects -f sign-build=false`; watch with `gh run watch`. Expected: success (also first CI verification of e3b09fd's build fixes). On "job was not acquired" (runner capacity), rerun later; on compile errors, fix in the owning task's files and commit `fix(interrupt-guard): …`.

### Task 6: Deploy and manual check (with the user)

- [ ] **Step 1:** Deploy per the usual steps (quit app, `trash /Applications/meetily.app`, `cp -R`, `xattr -dr com.apple.quarantine`, open).
- [ ] **Step 2:** Manual checklist (headphones on, play a YouTube talk as "others"): talk over it → tone + flash; keep talking 2 s → System Settings ▸ Sound ▸ Input shows muted / level 0; stop the video → unmuted ~1 s later; toggle off while muted → unmuted; stop recording while muted → unmuted; `kill -9` the app while muted → relaunch → unmuted and log shows recovery; on MacBook speakers → pill shows "· nudge" and never mutes; pre-muted mic stays muted after an Unmute.
