//! Linux. What depends on the display server is in `x11`. Installed apps and the controls of other apps are not, so
//! they have their own files.
mod apps;
mod atspi;
mod x11;

pub use apps::{find_app, launch};
pub use atspi::{password_focused, read_ui, start};
pub use x11::{activate, active_window, button, capture, close, displays, hold, idle_seconds, keep_above, move_pointer, pass_through, press, ready,
              show_box, type_text, watch_escape, wheel, windows};

pub fn is_locked() -> bool {
    let Ok(session) = std::env::var("XDG_SESSION_ID") else { return false };
    let output = std::process::Command::new("loginctl").args(["show-session", &session, "-p", "LockedHint", "--value"]).output();
    output.is_ok_and(|o| o.stdout.starts_with(b"yes"))
}
pub fn kill(pid: u32) { if pid > 1 { unsafe { libc::kill(pid as i32, libc::SIGKILL); } } }
