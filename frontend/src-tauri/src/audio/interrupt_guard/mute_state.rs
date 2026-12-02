// Remembers that the interrupt guard muted the mic, so the mic can be
// restored on the next launch if the app dies while muted. Pure file I/O,
// unit-testable without CoreAudio.

use std::path::Path;

/// How the mic was muted, and what restores it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum MuteRecord {
    /// The device's mute switch was turned on.
    MuteProperty { device_uid: String },
    /// The device has no mute switch; its input volume was set to 0.
    Volume { device_uid: String, previous: f32 },
}

/// What an attempt to mute the mic did.
#[derive(Debug, Clone, PartialEq)]
pub enum MuteOutcome {
    Muted(MuteRecord),
    /// The user had already muted it; leave it alone.
    AlreadyMuted,
    /// The mic can't be muted (reason inside).
    Unsupported(String),
}

pub const STATE_FILE: &str = "mic_mute_state.json";

/// Write the record to `dir`, atomically (temp file, then rename).
///
/// # Errors
/// Returns a message naming the file when it can't be written.
pub fn save(dir: &Path, record: &MuteRecord) -> Result<(), String> {
    let path = dir.join(STATE_FILE);
    let tmp = dir.join(format!("{STATE_FILE}.tmp"));
    let json = serde_json::to_string(record)
        .map_err(|e| format!("Failed to encode mic mute state: {e}"))?;
    std::fs::write(&tmp, json)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

/// Read the record left in `dir`, if any.
///
/// # Errors
/// Returns a message naming the file when it exists but can't be read.
pub fn load(dir: &Path) -> Result<Option<MuteRecord>, String> {
    let path = dir.join(STATE_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Failed to read {}: {e}", path.display())),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("Unreadable {}: {e}", path.display()))
}

/// Remove the record from `dir`; a missing file is fine.
///
/// # Errors
/// Returns a message naming the file when it can't be removed.
pub fn clear(dir: &Path) -> Result<(), String> {
    let path = dir.join(STATE_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to remove {}: {e}", path.display())),
    }
}

/// Persist a successful mute before it counts.
///
/// # Errors
/// `Unsupported` returns its reason. A save failure returns a message; the
/// caller must then restore the mic, since nothing would restore it after a
/// crash.
pub fn persist_mute(outcome: MuteOutcome, dir: &Path) -> Result<Option<MuteRecord>, String> {
    match outcome {
        MuteOutcome::Muted(record) => {
            save(dir, &record)?;
            Ok(Some(record))
        }
        MuteOutcome::AlreadyMuted => Ok(None),
        MuteOutcome::Unsupported(reason) => Err(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property() -> MuteRecord {
        MuteRecord::MuteProperty {
            device_uid: "BuiltInMicrophoneDevice".to_string(),
        }
    }

    fn volume() -> MuteRecord {
        MuteRecord::Volume {
            device_uid: "usb-mic-1".to_string(),
            previous: 0.62,
        }
    }

    #[test]
    fn round_trip_mute_property() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &property()).unwrap();
        assert_eq!(load(dir.path()).unwrap(), Some(property()));
    }

    #[test]
    fn round_trip_volume_keeps_previous() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &volume()).unwrap();
        assert_eq!(load(dir.path()).unwrap(), Some(volume()));
    }

    #[test]
    fn load_missing_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()).unwrap(), None);
    }

    #[test]
    fn load_corrupt_is_err() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(STATE_FILE), "{").unwrap();
        let err = load(dir.path()).unwrap_err();
        assert!(err.contains(STATE_FILE), "{err}");
    }

    #[test]
    fn clear_missing_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        assert!(clear(dir.path()).is_ok());
    }

    #[test]
    fn leftover_state_file_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &volume()).unwrap();
        // A later launch finds it, restores, and clears it.
        assert_eq!(load(dir.path()).unwrap(), Some(volume()));
        clear(dir.path()).unwrap();
        assert!(!dir.path().join(STATE_FILE).exists());
        assert_eq!(load(dir.path()).unwrap(), None);
    }

    #[test]
    fn failed_mute_leaves_no_state() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join(STATE_FILE);

        let err = persist_mute(
            MuteOutcome::Unsupported("no mute control".into()),
            dir.path(),
        );
        assert_eq!(err, Err("no mute control".to_string()));
        assert!(!state.exists());

        assert_eq!(
            persist_mute(MuteOutcome::AlreadyMuted, dir.path()),
            Ok(None)
        );
        assert!(!state.exists());

        let not_a_dir = dir.path().join("file");
        std::fs::write(&not_a_dir, "x").unwrap();
        let err = persist_mute(MuteOutcome::Muted(property()), &not_a_dir).unwrap_err();
        assert!(err.contains("file"), "{err}");

        let saved = persist_mute(MuteOutcome::Muted(property()), dir.path());
        assert_eq!(saved, Ok(Some(property())));
        assert!(state.exists());
    }
}
