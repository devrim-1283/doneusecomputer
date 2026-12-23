//! Linux. What depends on the display server is in `x11` or `wayland`; the feature `wayland` picks one at build time.
//! Installed apps and the controls of other apps are the same on both, so they have their own files.

/// One line on stderr when USECOMPUTER_DEBUG is set: `debug!("x11", "...")`. Never pass it what the user or the agent
/// types, window titles, or the target of a launch. These lines end up in bug reports.
macro_rules! debug {
    ($area:literal, $($text:tt)*) => { if super::debugging() { eprintln!("[{}] {}", $area, format_args!($($text)*)) } };
}

mod apps;
mod atspi;
mod keysyms;
#[cfg(feature = "wayland")]
mod hyprland;
#[cfg(feature = "wayland")]
mod keymap;
#[cfg(feature = "wayland")]
mod layer;
#[cfg(feature = "wayland")]
mod raster;
#[cfg(feature = "wayland")]
mod wayland;
#[cfg(not(feature = "wayland"))]
mod x11;
#[cfg(feature = "wayland")]
use wayland as display;
// Cargo cannot leave out a dependency when a feature is on, and warns about one that is not used.
#[cfg(feature = "wayland")]
use x11rb as _;
#[cfg(not(feature = "wayland"))]
use x11 as display;

use super::Rect;
use image::RgbImage;

use std::ffi::OsString;
use std::sync::LazyLock;

pub use apps::{find_app, launch};
pub use atspi::{password_focused, read_ui};
#[cfg(feature = "wayland")]
pub use display::run_box;
pub use display::{activate, active_window, behind_box, button, capture, close, displays, hold, idle_seconds, is_clear, is_locked, keep_above, move_pointer, pass_through,
                  press, ready, show_box, type_text, watch_escape, wheel, windows};

pub fn start() {
    atspi::start();
    display::start();
}

fn debugging() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| turns_on(std::env::var_os("USECOMPUTER_DEBUG")));
    *ON
}
/// Empty and 0 mean off, so a script can pass the variable on without looking at it.
fn turns_on(value: Option<OsString>) -> bool { value.is_some_and(|v| !v.is_empty() && v != "0") }

/// Puts `pixels` into the part of the picture they belong to, or gray if there are none.
fn paint(picture: &mut RgbImage, area: Rect, part: Rect, pixels: Option<&RgbImage>) {
    let Some(shown) = part.overlap(&area) else { return };
    for y in 0..shown.h { for x in 0..shown.w {
        let color = pixels.map_or(image::Rgb([128, 128, 128]), |p| *p.get_pixel((shown.x - part.x + x) as u32, (shown.y - part.y + y) as u32));
        picture.put_pixel((shown.x - area.x + x) as u32, (shown.y - area.y + y) as u32, color);
    } }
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
