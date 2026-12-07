// Interrupt guard: during a recording, coaches the user on turn-taking,
// nudges them when they talk over someone or jump in too fast, and mutes
// their microphone if they keep talking over someone. The pipeline feeds
// `GuardTap` every mixing window; decisions are carried out here, off the
// audio path.

mod cue;
pub mod detector;
mod mic_mute;
mod mute_state;
mod overlay;
pub mod turn_coach;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use log::{error, info, warn};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::mpsc;

use cue::Cue;
use detector::{rms, GuardConfig, GuardDecision, InterruptGuard, Nudge, NudgeKind, WindowInput};
use mute_state::{MuteOutcome, MuteRecord, RestoreOutcome};
use turn_coach::{CoachConfig, CoachSnapshot, TurnCoach};

/// Guard events (nudges, mute state) the frontend listens to.
pub const EVENT: &str = "interrupt-guard";
/// Coaching snapshots, a few per second during a recording.
pub const COACH_EVENT: &str = "turn-coach";

/// Send a coaching snapshot at least this often.
const SNAPSHOT_EVERY_MS: u64 = 500;

/// The user's settings (Settings ▸ Recording ▸ Interrupt guard).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GuardSettings {
    /// Mute the mic at all (off: nudges and coaching only).
    pub mute: bool,
    #[serde(flatten)]
    pub guard: GuardConfig,
    #[serde(flatten)]
    pub coach: CoachConfig,
    /// Play a sound on nudges and listen mode.
    pub sound_nudge: bool,
    /// Play a sound when muted and unmuted.
    pub sound_mute: bool,
    /// Show the big alert in the middle of the screen.
    pub centre_alert: bool,
}

impl Default for GuardSettings {
    fn default() -> Self {
        Self {
            // Alerts only by default: the user mutes themselves.
            mute: false,
            guard: GuardConfig::default(),
            coach: CoachConfig::default(),
            sound_nudge: true,
            sound_mute: true,
            centre_alert: true,
        }
    }
}

static SETTINGS: LazyLock<Mutex<GuardSettings>> =
    LazyLock::new(|| Mutex::new(GuardSettings::default()));

fn settings() -> GuardSettings {
    *SETTINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The user's on/off switch; read by the pipeline every window.
static ENABLED: AtomicBool = AtomicBool::new(true);
/// True between `start_session` and `end_session`. The pipeline keeps
/// flushing audio after a stop; this keeps that tail from muting again.
static SESSION_LIVE: AtomicBool = AtomicBool::new(false);
/// Set when the user asks to be unmuted now; the pipeline then resets the
/// detector so it doesn't think the mic is still muted.
static UNMUTE_REQUESTED: AtomicBool = AtomicBool::new(false);
/// The mute currently in force, if the guard muted the mic.
static ACTIVE: Mutex<Option<MuteRecord>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum GuardEvent {
    Started {
        mute_allowed: bool,
        device: String,
    },
    Nudge {
        kind: NudgeKind,
        ms: u32,
        recent: u32,
        count: u32,
    },
    ListenMode {
        on: bool,
    },
    Muted {
        count: u32,
    },
    Unmuted,
    MuteFailed {
        message: String,
    },
    RestoreFailed {
        message: String,
    },
}

/// What the pipeline hands to the session task.
enum TapMessage {
    Decision(GuardDecision, u32),
    Snapshot(CoachSnapshot),
}

/// The pipeline's end of the guard: judges each window, keeps the coach up
/// to date, and forwards decisions and snapshots to the session task.
pub struct GuardTap {
    guard: InterruptGuard,
    coach: TurnCoach,
    messages: mpsc::UnboundedSender<TapMessage>,
    /// Set by the session task when the mic turns out to be unmutable.
    mute_unavailable: Arc<AtomicBool>,
    muting_given_up: bool,
    ms_since_snapshot: u64,
}

impl GuardTap {
    /// Feed one step of `ms` (a VAD frame): both channels' VAD state and the
    /// mic samples for it.
    pub fn on_window(&mut self, me_vad: bool, others_vad: bool, mic_window: &[f32], ms: u64) {
        if !self.muting_given_up && self.mute_unavailable.load(Ordering::SeqCst) {
            self.muting_given_up = true;
            self.guard.mute_unavailable();
            self.coach.set_mute_allowed(false);
        }
        let decisions = self.judge(me_vad, others_vad, mic_window, ms);
        // The coach runs even with the guard switched off.
        self.coach.on_window(me_vad, others_vad, &decisions, ms);
        for decision in &decisions {
            self.send(TapMessage::Decision(*decision, self.guard.interruptions()));
        }
        self.ms_since_snapshot += ms;
        if !decisions.is_empty() || self.ms_since_snapshot >= SNAPSHOT_EVERY_MS {
            self.ms_since_snapshot = 0;
            let snapshot = self.coach.snapshot();
            self.send(TapMessage::Snapshot(snapshot));
        }
    }

    fn judge(
        &mut self,
        me_vad: bool,
        others_vad: bool,
        mic_window: &[f32],
        ms: u64,
    ) -> Vec<GuardDecision> {
        if UNMUTE_REQUESTED.swap(false, Ordering::SeqCst) {
            // Already unmuted by the command; the detector and coach catch up.
            if self.guard.reset().is_some() {
                return vec![GuardDecision::Unmute];
            }
        }
        if !ENABLED.load(Ordering::Relaxed) {
            return self.guard.reset().into_iter().collect();
        }
        let input = WindowInput {
            me_vad,
            others_vad,
            mic_rms: rms(mic_window),
            ms,
        };
        self.guard.on_window(input)
    }

    fn send(&self, message: TapMessage) {
        // The receiver only goes away when the app is shutting down.
        let _ = self.messages.send(message);
    }
}

/// Start the guard for a recording. `None` without system audio, since
/// there is then no "others" channel to compare against.
pub fn start_session<R: Runtime>(
    app: AppHandle<R>,
    mic_device_name: String,
    system_audio: bool,
) -> Option<GuardTap> {
    if !system_audio {
        info!("Interrupt guard off for this recording: no system audio captured");
        return None;
    }
    let config = settings();
    let on_speakers = mic_mute::output_is_loudspeaker();
    let mute_allowed = config.mute && !on_speakers;
    SESSION_LIVE.store(true, Ordering::SeqCst);
    if config.centre_alert {
        overlay::open(&app);
    }
    info!(
        "Interrupt guard ready (mic '{}', {})",
        mic_device_name,
        if mute_allowed {
            "nudge then mute"
        } else if on_speakers {
            "nudge only: output is a loudspeaker"
        } else {
            "nudge only: muting is off in settings"
        }
    );
    emit(
        &app,
        GuardEvent::Started {
            mute_allowed,
            device: mic_device_name.clone(),
        },
    );

    let (tx, mut rx) = mpsc::unbounded_channel::<TapMessage>();
    let mute_unavailable = Arc::new(AtomicBool::new(false));
    let unavailable = Arc::clone(&mute_unavailable);
    tauri::async_runtime::spawn(async move {
        while let Some(message) = rx.recv().await {
            match message {
                TapMessage::Decision(decision, count) => {
                    on_decision(&app, &mic_device_name, decision, count, &unavailable);
                }
                TapMessage::Snapshot(snapshot) => {
                    if let Err(e) = app.emit(COACH_EVENT, snapshot) {
                        warn!("Interrupt guard: failed to emit coaching: {e}");
                    }
                }
            }
        }
    });
    Some(GuardTap {
        guard: InterruptGuard::new(mute_allowed, config.guard),
        coach: TurnCoach::new(config.coach, mute_allowed),
        messages: tx,
        mute_unavailable,
        muting_given_up: false,
        ms_since_snapshot: 0,
    })
}

/// Stop muting for this recording and restore the mic if the guard muted
/// it. Safe to call more than once.
pub fn end_session<R: Runtime>(app: &AppHandle<R>) {
    SESSION_LIVE.store(false, Ordering::SeqCst);
    overlay::close(app);
    unmute_now(app);
}

/// Undo the guard's mute, if any, and tell the frontend how it went. A
/// failed restore keeps the record (and the recovery file) for a retry.
fn unmute_now<R: Runtime>(app: &AppHandle<R>) {
    match mute_state::restore_slot(&ACTIVE, mic_mute::restore) {
        RestoreOutcome::NothingToRestore => {}
        RestoreOutcome::Restored(_) => {
            match state_dir(app) {
                Ok(dir) => clear_state(&dir),
                Err(e) => error!("Interrupt guard: {e}"),
            }
            if settings().sound_mute {
                cue::play(Cue::Unmuted);
            }
            emit(app, GuardEvent::Unmuted);
        }
        RestoreOutcome::Failed(message) => {
            error!("Interrupt guard: {message}");
            emit(app, GuardEvent::RestoreFailed { message });
        }
    }
}

/// Restore a mute left behind by a crash.
pub fn recover_on_launch<R: Runtime>(app: &AppHandle<R>) {
    let dir = match state_dir(app) {
        Ok(dir) => dir,
        Err(e) => {
            error!("Interrupt guard recovery skipped: {e}");
            return;
        }
    };
    match mute_state::load(&dir) {
        Ok(None) => {}
        Ok(Some(record)) => {
            warn!("Interrupt guard: mic was left muted ({record:?}); restoring it");
            match mic_mute::restore(&record) {
                Ok(()) => clear_state(&dir),
                Err(e) => error!("Interrupt guard: failed to restore the mic after a crash: {e}"),
            }
        }
        Err(e) => {
            error!("Interrupt guard: {e}; removing it");
            clear_state(&dir);
        }
    }
}

/// Turn the guard on or off. Turning it off unmutes right away.
#[tauri::command]
pub fn set_interrupt_guard_enabled<R: Runtime>(app: AppHandle<R>, enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    info!(
        "Interrupt guard {}",
        if enabled { "enabled" } else { "disabled" }
    );
    if !enabled {
        unmute_now(&app);
    }
}

/// Store the user's settings. Thresholds apply from the next recording;
/// sounds right away.
#[tauri::command]
pub fn set_interrupt_guard_settings(settings: GuardSettings) {
    info!("Interrupt guard settings: {settings:?}");
    *SETTINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = settings;
}

/// Unmute right away without turning the guard off (the user clicked the
/// muted pill).
#[tauri::command]
pub fn interrupt_guard_unmute_now<R: Runtime>(app: AppHandle<R>) {
    info!("Interrupt guard: unmuted by the user");
    UNMUTE_REQUESTED.store(true, Ordering::SeqCst);
    unmute_now(&app);
}

fn on_decision<R: Runtime>(
    app: &AppHandle<R>,
    device: &str,
    decision: GuardDecision,
    count: u32,
    unavailable: &AtomicBool,
) {
    match decision {
        GuardDecision::Nudge(nudge_info) => nudge(app, nudge_info, count),
        GuardDecision::Mute => mute(app, device, count, unavailable),
        GuardDecision::Unmute => unmute_now(app),
        GuardDecision::ListenMode(on) => {
            if on && settings().sound_nudge && SESSION_LIVE.load(Ordering::SeqCst) {
                cue::play(Cue::ListenMode);
            }
            emit(app, GuardEvent::ListenMode { on });
        }
    }
}

fn nudge<R: Runtime>(app: &AppHandle<R>, nudge: Nudge, count: u32) {
    // Windows flushed after a stop can still produce nudges; stay quiet.
    if !SESSION_LIVE.load(Ordering::SeqCst) {
        return;
    }
    if settings().sound_nudge {
        match nudge.kind {
            NudgeKind::Overlap => cue::play(Cue::TalkedOver),
            NudgeKind::QuickJumpIn => cue::play(Cue::JumpedIn),
            // Follow-ups explain a talk-over that already beeped.
            NudgeKind::CutOff | NudgeKind::Interjection => {}
        }
    }
    emit(
        app,
        GuardEvent::Nudge {
            kind: nudge.kind,
            ms: nudge.ms,
            recent: nudge.recent,
            count,
        },
    );
}

/// Mute the mic. If that can't be done safely, tell the user once and
/// give up muting for the session (nudges continue).
fn mute<R: Runtime>(app: &AppHandle<R>, device: &str, count: u32, unavailable: &AtomicBool) {
    if !SESSION_LIVE.load(Ordering::SeqCst) {
        info!("Interrupt guard: recording stopped; not muting");
        return;
    }
    let outcome = mic_mute::mute_input(device);
    let muted = match &outcome {
        MuteOutcome::Muted(record) => Some(record.clone()),
        MuteOutcome::AlreadyMuted | MuteOutcome::Unsupported(_) => None,
    };
    let persisted = state_dir(app).and_then(|dir| mute_state::persist_mute(outcome, &dir));
    match persisted {
        Ok(Some(record)) => {
            *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(record);
            if !SESSION_LIVE.load(Ordering::SeqCst) {
                // The recording stopped while we were muting.
                unmute_now(app);
                return;
            }
            info!("Interrupt guard: muted '{device}'");
            if settings().sound_mute {
                cue::play(Cue::Muted);
            }
            emit(app, GuardEvent::Muted { count });
        }
        Ok(None) => info!("Interrupt guard: '{device}' was already muted; left alone"),
        Err(message) => {
            // Never stay muted without a recovery file.
            if let Some(record) = muted {
                if let Err(e) = mic_mute::restore(&record) {
                    error!("Interrupt guard: failed to undo mute: {e}");
                }
            }
            warn!("Interrupt guard: can't mute, nudging only from now on: {message}");
            if !unavailable.swap(true, Ordering::SeqCst) {
                emit(app, GuardEvent::MuteFailed { message });
            }
        }
    }
}

fn clear_state(dir: &std::path::Path) {
    if let Err(e) = mute_state::clear(dir) {
        error!("Interrupt guard: {e}");
    }
}

fn state_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("No app data folder for the mic mute state: {e}"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    Ok(dir)
}

fn emit<R: Runtime>(app: &AppHandle<R>, event: GuardEvent) {
    if let Err(e) = app.emit(EVENT, event) {
        warn!("Interrupt guard: failed to emit event: {e}");
    }
}
