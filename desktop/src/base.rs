//! Small things every other file needs: where state lives, JSON lines, text helpers.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The experimental Wayland build can be installed next to the normal one. So it has a name of its own in Claude Code.
pub const NAME: &str = if cfg!(all(target_os = "linux", feature = "wayland")) { "usecomputer-wayland" } else { "usecomputer" };
/// Every error is a sentence for the model or the user.
pub type Res<T> = Result<T, String>;

/// Set when the user stops the work or the client gives up on a call.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn set(&self) { self.0.store(true, Ordering::Relaxed) }
    pub fn is_set(&self) -> bool { self.0.load(Ordering::Relaxed) }
}

pub fn pause(seconds: f64) { std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0))) }

/// A panic in one call must not take the whole app down with it.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(|e| e.into_inner()) }

// MARK: Paths

fn variable(name: &str) -> Option<PathBuf> { std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from) }

pub fn user_home() -> PathBuf {
    variable(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|| PathBuf::from("."))
}

/// USECOMPUTER_HOME moves all state elsewhere, for tests.
pub fn state_dir() -> PathBuf {
    if let Some(custom) = variable("USECOMPUTER_HOME") { return custom }
    if cfg!(windows) {
        variable("LOCALAPPDATA").unwrap_or_else(user_home).join("UseComputer")
    } else {
        variable("XDG_DATA_HOME").unwrap_or_else(|| user_home().join(".local/share")).join("usecomputer")
    }
}
/// Files that belong to one of the two Linux builds. Rules, notes and the audit log are the same for both.
pub fn own_file(name: &str) -> PathBuf {
    state_dir().join(if NAME == "usecomputer" { name.to_string() } else { format!("{NAME}-{name}") })
}
pub fn policy_file() -> PathBuf { state_dir().join("policy.json") }
pub fn audit_dir() -> PathBuf { state_dir().join("audit") }

/// Installed by an administrator. Its values win over the user's file.
pub fn managed_policy_file() -> PathBuf {
    if cfg!(windows) {
        variable("ProgramData").unwrap_or_else(|| PathBuf::from("C:\\ProgramData")).join("UseComputer").join("policy.json")
    } else {
        PathBuf::from("/etc/usecomputer/policy.json")
    }
}

/// The file that starts this program again. In an AppImage the running program lies in a folder that is gone when it ends.
pub fn program() -> Res<PathBuf> {
    static PROGRAM: OnceLock<Res<PathBuf>> = OnceLock::new();
    PROGRAM.get_or_init(|| Ok(app_image().unwrap_or(std::env::current_exe().map_err(|e| e.to_string())?))).clone()
}
fn app_image() -> Option<PathBuf> { image_of(&std::env::current_exe().ok()?, variable("APPDIR"), variable("APPIMAGE")) }
/// Programs started from another AppImage, such as a terminal, inherit the variables of that one.
fn image_of(running: &Path, folder: Option<PathBuf>, image: Option<PathBuf>) -> Option<PathBuf> { image.filter(|_| folder.is_some_and(|f| running.starts_with(f))) }
/// The variables of the AppImage would confuse the programs started from here. Call it before there are any threads.
pub fn leave_app_image() {
    if app_image().is_none() || program().is_err() { return }
    // SAFETY: nothing else runs yet that could read the environment.
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] { unsafe { std::env::remove_var(name) } }
}

pub fn prepare_state() -> Res<()> {
    std::fs::create_dir_all(audit_dir()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(state_dir(), std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) => user_home().join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(path),
    }
}

// MARK: Text

pub fn json_line(value: &Value) -> Vec<u8> { format!("{value}\n").into_bytes() }

/// Lower case without accents, so "Günaydın" matches "gunaydin".
pub fn fold(text: &str) -> String {
    text.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)).map(|c| if c == 'ı' { 'i' } else { c }).collect()
}

pub fn first(text: &str, count: usize) -> String { text.chars().take(count).collect() }

/// Keeps the start and the end; errors are usually at the end.
pub fn clip(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit { return text.to_string() }
    let half = limit / 2;
    let end: String = text.chars().skip(count - half).collect();
    format!("{}\n[... {} characters left out ...]\n{end}", first(text, half), count - 2 * half)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn starts_the_app_image_again_and_not_its_folder() {
        let find = |running: &str, folder: &str| image_of(Path::new(running), Some(folder.into()), Some("/home/a/Use.AppImage".into()));
        assert_eq!(find("/tmp/.mount_UseX/usr/bin/usecomputer", "/tmp/.mount_UseX"), Some("/home/a/Use.AppImage".into()));
        assert_eq!(find("/usr/bin/usecomputer", "/tmp/.mount_Terminal"), None);
        assert_eq!(image_of(Path::new("/usr/bin/usecomputer"), None, None), None);
    }
    #[test] fn the_two_builds_do_not_share_their_socket() {
        let socket = own_file("mcp.sock");
        assert_eq!(socket.file_name().unwrap().to_str(), Some(if cfg!(all(target_os = "linux", feature = "wayland")) { "usecomputer-wayland-mcp.sock" } else { "mcp.sock" }));
    }
}
