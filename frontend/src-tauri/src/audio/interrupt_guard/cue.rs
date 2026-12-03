// Sounds that tell the user what the guard did. Played by the OS rather than
// the webview, so they are heard even when Meetily is behind the call app.

/// What to tell the user by ear.
#[derive(Debug, Clone, Copy)]
pub enum Cue {
    /// Talking over someone.
    TalkedOver,
    /// Starting too soon after they stopped.
    JumpedIn,
    /// Repeated interruptions: listen mode started.
    ListenMode,
    /// The mic was just muted.
    Muted,
    /// The mic is live again.
    Unmuted,
}

#[cfg(target_os = "macos")]
pub fn play(cue: Cue) {
    let sound = match cue {
        Cue::TalkedOver => "Tink",
        Cue::JumpedIn => "Morse",
        Cue::ListenMode => "Sosumi",
        Cue::Muted => "Funk",
        Cue::Unmuted => "Pop",
    };
    let path = format!("/System/Library/Sounds/{sound}.aiff");
    // afplay blocks until the sound ends; keep that off the async runtime.
    std::thread::spawn(move || {
        let result = std::process::Command::new("/usr/bin/afplay")
            .args(["-v", "0.5", &path])
            .status();
        if let Err(e) = result {
            log::warn!("Interrupt guard: failed to play {path}: {e}");
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn play(_cue: Cue) {}
