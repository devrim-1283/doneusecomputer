//! Linux. What depends on the display server is in `x11`. Installed apps and the controls of other apps are not, so
//! they have their own files.

/// One line on stderr when USECOMPUTER_DEBUG is set: `debug!("x11", "...")`. Never pass it what the user or the agent
/// types, window titles, or the target of a launch. These lines end up in bug reports.
macro_rules! debug {
    ($area:literal, $($text:tt)*) => { if super::debugging() { eprintln!("[{}] {}", $area, format_args!($($text)*)) } };
}

mod apps;
mod atspi;
mod x11;

use std::ffi::OsString;
use std::sync::LazyLock;

pub use apps::{find_app, launch};
pub use atspi::{password_focused, read_ui, start};
pub use x11::{activate, active_window, button, capture, close, displays, hold, idle_seconds, keep_above, move_pointer, pass_through, press, ready,
              show_box, type_text, watch_escape, wheel, windows};

fn debugging() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| turns_on(std::env::var_os("USECOMPUTER_DEBUG")));
    *ON
}
/// Empty and 0 mean off, so a script can pass the variable on without looking at it.
fn turns_on(value: Option<OsString>) -> bool { value.is_some_and(|v| !v.is_empty() && v != "0") }

pub fn is_locked() -> bool {
    let Ok(session) = std::env::var("XDG_SESSION_ID") else { return false };
    let output = std::process::Command::new("loginctl").args(["show-session", &session, "-p", "LockedHint", "--value"]).output();
    output.is_ok_and(|o| o.stdout.starts_with(b"yes"))
}
pub fn kill(pid: u32) { if pid > 1 { unsafe { libc::kill(pid as i32, libc::SIGKILL); } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn debug_output_is_off_unless_asked_for() {
        for (value, on) in [(None, false), (Some(""), false), (Some("0"), false), (Some("1"), true), (Some("true"), true)] {
            assert_eq!(turns_on(value.map(OsString::from)), on, "{value:?}");
        }
    }
}
