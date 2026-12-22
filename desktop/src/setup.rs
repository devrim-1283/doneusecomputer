//! Makes a new computer ready: installs Claude Code if it is missing, connects this program to it and offers the sign-in.
//! The app does this when it starts; `usecomputer setup` does the first two steps without a window.
use crate::agent::find_claude;
use crate::base::*;
use crate::hub::{Ask, Hub, Role};
use crate::policy::Policy;
use crate::shell;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Anthropic's own installer, for this user only. It checks the checksum of what it downloads.
const INSTALL: &str = if cfg!(windows) {
    "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol='Tls12'; Invoke-RestMethod https://claude.ai/install.ps1 | Invoke-Expression"
} else {
    "set -o pipefail; curl -fsSL https://claude.ai/install.sh | bash"
};
const SIGN_IN: &str = "Giriş yap";

/// A copy with its own state (tests, a second instance) must not change the user's Claude Code.
fn is_separate_copy() -> bool { std::env::var_os("USECOMPUTER_HOME").is_some() }

pub fn at_start(hub: &Hub, policy: &Policy, cancel: &Cancel) {
    if is_separate_copy() { return }
    let say = |text: &str| hub.post(Role::Note, text);
    match prepare(policy, &say) {
        Ok(claude) => offer_sign_in(hub, &claude, cancel),
        Err(problem) => say(&problem),
    }
}

pub fn prepare(policy: &Policy, say: &dyn Fn(&str)) -> Res<PathBuf> {
    let custom = policy.claude_path.as_deref();
    let claude = match find_claude(custom) {
        Err(missing) if !policy.install_claude => return Err(missing),
        Err(_) => { say("Claude Code bu bilgisayarda yok, kuruluyor. Bir iki dakika sürebilir."); install(custom, say)? }
        Ok(claude) => claude,
    };
    connect(&claude, say)?;
    Ok(claude)
}

fn install(custom: Option<&str>, say: &dyn Fn(&str)) -> Res<PathBuf> {
    let output = shell::run(INSTALL, None, 900.0, &Cancel::default())?;
    let claude = find_claude(custom).map_err(|_| format!("Claude Code kurulamadı. İnternet bağlantını denetleyip UseComputer'ı yeniden aç.\n{}", clip(&output, 600)))?;
    say("Claude Code kuruldu.");
    Ok(claude)
}

/// Adds the MCP entry once for each place this program runs from. Someone who removes the entry does not get it back.
fn connect(claude: &Path, say: &dyn Fn(&str)) -> Res<()> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    let mark = state_dir().join("connected.txt");
    if std::fs::read_to_string(&mark).is_ok_and(|earlier| earlier == program) { return Ok(()) }
    let _ = call(claude, &["mcp", "remove", "--scope", "user", "usecomputer"]);
    let (added, output) = call(claude, &["mcp", "add", "--scope", "user", "usecomputer", "--", &program, "mcp"])?;
    if !added { return Err(format!("UseComputer, Claude Code'a bağlanamadı. {}", clip(&output, 600))) }
    std::fs::write(mark, &program).map_err(|e| e.to_string())?;
    say("UseComputer, Claude Code'a bağlandı. Açık oturumlar yeniden başlayınca görür.");
    Ok(())
}

fn offer_sign_in(hub: &Hub, claude: &Path, cancel: &Cancel) {
    if !is_signed_out(claude) { return }
    let answer = hub.prompt(Ask::Approval, "Claude hesabına giriş yapılsın mı? Tarayıcı açılır.", "", &[SIGN_IN, "Sonra"], 86_400.0, cancel);
    if answer.as_deref() != Some(SIGN_IN) { return }
    let _ = call(claude, &["auth", "login"]);
    hub.post(Role::Note, if is_signed_out(claude) { "Giriş tamamlanmadı. Terminalde `claude auth login` yazarak da girebilirsin." } else { "Giriş yapıldı. Ne yapayım?" });
}

/// False if Claude Code gives no clear answer, so nobody is asked without reason.
fn is_signed_out(claude: &Path) -> bool { call(claude, &["auth", "status"]).is_ok_and(|(_, output)| says_signed_out(&output)) }
fn says_signed_out(status: &str) -> bool { serde_json::from_str::<Value>(status).is_ok_and(|status| status["loggedIn"] == false) }

fn call(claude: &Path, arguments: &[&str]) -> Res<(bool, String)> {
    let output = shell::quiet(Command::new(claude).args(arguments).env_remove("CLAUDECODE").stdin(Stdio::null())).output()
        .map_err(|e| format!("Claude Code başlamadı: {e}"))?;
    Ok((output.status.success(), format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn asks_for_a_sign_in_only_when_it_is_clear() {
        assert!(says_signed_out("{\"loggedIn\": false, \"authMethod\": \"none\"}"));
        assert!(!says_signed_out("{\"loggedIn\": true}") && !says_signed_out("{}") && !says_signed_out("error: unknown command"));
    }
}
