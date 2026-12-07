// The big alert in the middle of the screen: a transparent, always-on-top
// window that shows the `/guard-overlay` page. It stays open for the whole
// recording and draws nothing until there is an alert, so showing an alert
// never steals focus from the call app. Clicks pass through it except while
// an alert is showing (the page toggles that), when it can be dragged and
// dismissed.

use log::{info, warn};
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "guard-overlay";
const WIDTH: f64 = 760.0;
const HEIGHT: f64 = 260.0;

/// Open the overlay window for this recording (no-op if already open).
pub fn open<R: Runtime>(app: &AppHandle<R>) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("guard-overlay.html".into()))
        .title("Meetily alert")
        .inner_size(WIDTH, HEIGHT)
        .center()
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        // The first click on X / Unmute must work even though the call app
        // has focus, not just focus this window.
        .accept_first_mouse(true)
        .build();
    match built {
        Ok(window) => {
            if let Err(e) = window.set_ignore_cursor_events(true) {
                warn!("Interrupt guard: overlay can't ignore clicks: {e}");
            }
            info!("Interrupt guard: alert overlay open");
        }
        Err(e) => warn!("Interrupt guard: failed to open the alert overlay: {e}"),
    }
}

/// Close the overlay window, if open.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(LABEL) {
        if let Err(e) = window.close() {
            warn!("Interrupt guard: failed to close the alert overlay: {e}");
        }
    }
}
