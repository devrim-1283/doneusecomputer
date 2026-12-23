//! What the agent may touch. The app enforces it; the model cannot change or skip it.
use crate::base::*;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule { Allow, Ask, Deny }

impl Rule {
    fn read(value: &Value) -> Res<Rule> {
        match value.as_str() {
            Some("allow") => Ok(Rule::Allow),
            Some("ask") => Ok(Rule::Ask),
            Some("deny") => Ok(Rule::Deny),
            _ => Err(format!("{value} is not allow, ask or deny")),
        }
    }
    fn name(self) -> &'static str { match self { Rule::Allow => "allow", Rule::Ask => "ask", Rule::Deny => "deny" } }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Policy {
    pub apps: BTreeMap<String, Rule>,
    pub default_app: Rule,
    pub shell: Rule,
    pub skills: bool,
    /// Every chat in the box starts as a normal Claude Code session, with the user's MCP servers, skills and files.
    pub full_access: bool,
    pub audit_typed_text: bool,
    pub audit_retention_days: u64,
    pub max_screenshot_edge: u32,
    pub agent_model: String,
    pub claude_path: Option<String>,
    /// Installs Claude Code at the start if it is missing.
    pub install_claude: bool,
    pub notes_folder: Option<String>,
    pub notes_vault: Option<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            apps: BTreeMap::new(), default_app: Rule::Ask, shell: Rule::Ask, skills: true, full_access: false, audit_typed_text: false,
            audit_retention_days: 90, max_screenshot_edge: 1440, agent_model: "opus".into(), claude_path: None, install_claude: true,
            notes_folder: None, notes_vault: None,
        }
    }
}

/// Never controllable, whatever the policy files say. Password stores, password windows, and apps in which a click
/// could approve the agent's own requests. Ids are lower case, without ".exe".
const SEALED: &[&str] = &[
    "usecomputer", "usecomputer-wayland", "claude", "claude-desktop",
    "1password", "bitwarden", "keepass", "keepass2", "keepassxc", "dashlane", "lastpass", "proton pass", "protonpass", "enpass",
    // Linux: keyrings and password prompts
    "seahorse", "org.gnome.seahorse.application", "kwalletmanager", "kwalletmanager5", "kwalletd5", "kwalletd6", "gcr-prompter",
    "polkit-gnome-authentication-agent-1", "polkit-kde-authentication-agent-1", "lxqt-policykit-agent", "lxpolkit",
    "pinentry", "pinentry-gtk-2", "pinentry-gnome3", "pinentry-qt", "ssh-askpass",
    // Windows: sign-in, elevation and credential windows
    "logonui", "consent", "credentialuibroker", "lockapp",
];
/// Sealed apps the agent may open, see, read and quit. Clicks and typing stay closed.
const VIEW_ONLY: &[&str] = &["claude", "claude-desktop"];
/// Parts of the desktop itself. They hold no user content of their own.
const DESKTOP: &[&str] = &["desktop", "explorer", "startmenuexperiencehost", "searchhost", "shellexperiencehost",
                           "gnome-shell", "plasmashell", "xfce4-panel", "xfdesktop", "cinnamon", "mate-panel", "lxqt-panel"];
const TERMINALS: &[&str] = &["windowsterminal", "powershell", "pwsh", "cmd", "conhost", "openconsole", "alacritty", "wezterm-gui",
                             "kitty", "konsole", "gnome-terminal-server", "gnome-terminal", "xterm", "xfce4-terminal", "ghostty", "ptyxis"];

pub fn normal_id(name: &str) -> String {
    let id = name.trim().to_lowercase();
    id.strip_suffix(".exe").map(str::to_string).unwrap_or(id)
}
fn listed(list: &[&str], ids: &[String]) -> bool { ids.iter().any(|id| list.contains(&id.as_str())) }
pub fn is_view_only(ids: &[String]) -> bool { listed(VIEW_ONLY, ids) }
pub fn is_terminal(ids: &[String]) -> bool { listed(TERMINALS, ids) }

impl Policy {
    /// An app has several ids (its window class and its program), and the strictest rule wins.
    pub fn rule(&self, ids: &[String]) -> Rule {
        if listed(SEALED, ids) { return Rule::Deny }
        self.own_rule(ids).unwrap_or(if listed(DESKTOP, ids) { Rule::Allow } else { self.default_app })
    }
    fn own_rule(&self, ids: &[String]) -> Option<Rule> {
        let rules: Vec<Rule> = ids.iter().filter_map(|id| self.apps.get(id).copied()).collect();
        [Rule::Deny, Rule::Ask, Rule::Allow].into_iter().find(|rule| rules.contains(rule))
    }
    pub fn view_rule(&self, ids: &[String]) -> Rule {
        let only_view = is_view_only(ids) && !ids.iter().any(|id| SEALED.contains(&id.as_str()) && !VIEW_ONLY.contains(&id.as_str()));
        if only_view { self.own_rule(ids).unwrap_or(self.default_app) } else { self.rule(ids) }
    }
    pub fn starts_full(&self) -> bool { self.full_access && self.skills && self.shell != Rule::Deny }
    pub fn asks_nothing(&self) -> bool { self.default_app == Rule::Allow && self.shell == Rule::Allow }

    /// Later layers win key by key; `apps` merges per app. Unknown keys are ignored, wrong values are an error.
    pub fn merge(layers: &[Value]) -> Res<Policy> {
        let mut policy = Policy::default();
        for layer in layers {
            for (key, value) in layer.as_object().ok_or("The policy is not a JSON object")? {
                policy.set(key, value).map_err(|e| format!("{key}: {e}"))?;
            }
        }
        Ok(policy)
    }

    fn set(&mut self, key: &str, value: &Value) -> Res<()> {
        match key {
            "apps" => self.set_apps(value)?,
            "defaultApp" => self.default_app = Rule::read(value)?,
            "shell" => self.shell = Rule::read(value)?,
            _ => return self.set_switch(key, value),
        }
        Ok(())
    }
    fn set_apps(&mut self, value: &Value) -> Res<()> {
        for (id, rule) in value.as_object().ok_or("not an object")? { self.apps.insert(normal_id(id), Rule::read(rule)?); }
        Ok(())
    }
    fn set_switch(&mut self, key: &str, value: &Value) -> Res<()> {
        let switch = match key {
            "skills" => &mut self.skills,
            "fullAccess" => &mut self.full_access,
            "installClaude" => &mut self.install_claude,
            "auditTypedText" => &mut self.audit_typed_text,
            _ => return self.set_number(key, value),
        };
        *switch = value.as_bool().ok_or("not true or false")?;
        Ok(())
    }
    fn set_number(&mut self, key: &str, value: &Value) -> Res<()> {
        let number = || value.as_u64().ok_or("not a number");
        match key {
            "auditRetentionDays" => self.audit_retention_days = number()?,
            "maxScreenshotEdge" => self.max_screenshot_edge = number()?.clamp(400, 4000) as u32,
            "agentModel" => self.agent_model = text(value)?,
            _ => return self.set_path(key, value),
        }
        Ok(())
    }
    fn set_path(&mut self, key: &str, value: &Value) -> Res<()> {
        let path = match key {
            "claudePath" => &mut self.claude_path,
            "notesFolder" => &mut self.notes_folder,
            "notesVault" => &mut self.notes_vault,
            _ => return Ok(()),
        };
        *path = optional(value)?;
        Ok(())
    }
}

fn text(value: &Value) -> Res<String> { value.as_str().map(str::to_string).ok_or_else(|| "not text".into()) }
fn optional(value: &Value) -> Res<Option<String>> { if value.is_null() { Ok(None) } else { text(value).map(Some) } }

#[derive(Default)]
pub struct PolicyStore {
    pub policy: Policy,
    pub problem: Option<String>,
    session_apps: HashSet<String>,
    session_shell: bool,
}

impl PolicyStore {
    /// Reads the files again on every call, so an edited policy takes effect at once. A broken file must not open
    /// anything up: everything is denied until it is fixed.
    pub fn reload(&mut self) {
        let read = Self::read(&policy_file()).and_then(|user| Policy::merge(&[user, Self::read(&managed_policy_file())?]));
        (self.policy, self.problem) = match read {
            Ok(policy) => (policy, None),
            Err(e) => (Policy { default_app: Rule::Deny, shell: Rule::Deny, ..Policy::default() }, Some(format!("policy.json is not valid: {e}"))),
        };
    }
    fn read(path: &Path) -> Res<Value> {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn app_rule(&self, ids: &[String], viewing: bool) -> Rule {
        let rule = if viewing { self.policy.view_rule(ids) } else { self.policy.rule(ids) };
        if rule == Rule::Ask && ids.iter().any(|id| self.session_apps.contains(id)) { Rule::Allow } else { rule }
    }
    pub fn shell_rule(&self) -> Rule {
        if self.policy.shell == Rule::Ask && self.session_shell { Rule::Allow } else { self.policy.shell }
    }
    pub fn allow_for_session(&mut self, ids: &[String]) { self.session_apps.extend(ids.iter().take(1).cloned()) }
    pub fn allow_shell_for_session(&mut self) { self.session_shell = true }

    pub fn allow_always(&mut self, ids: &[String]) -> Res<()> {
        let id = ids.first().cloned().unwrap_or_default();
        self.edit(|file| {
            let apps = file.entry("apps").or_insert_with(|| json!({}));
            if let Some(apps) = apps.as_object_mut() { apps.insert(id, json!("allow")); }
        })
    }
    /// "Work without asking". A managed policy still wins, and sealed apps stay closed.
    pub fn set_asks_nothing(&mut self, on: bool) -> Res<()> {
        let rule = if on { Rule::Allow } else { Rule::Ask }.name();
        self.edit(|file| { file.insert("defaultApp".into(), json!(rule)); file.insert("shell".into(), json!(rule)); })
    }
    pub fn set_full_access(&mut self, on: bool) -> Res<()> { self.edit(|file| { file.insert("fullAccess".into(), json!(on)); }) }
    pub fn set_model(&mut self, model: &str) -> Res<()> { self.edit(|file| { file.insert("agentModel".into(), json!(model)); }) }

    fn edit(&mut self, change: impl FnOnce(&mut Map<String, Value>)) -> Res<()> {
        let mut file = Self::read(&policy_file())?;
        change(file.as_object_mut().ok_or("The policy is not a JSON object")?);
        let pretty = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        let temporary = policy_file().with_extension("json.new");
        std::fs::write(&temporary, pretty).and_then(|_| std::fs::rename(&temporary, policy_file())).map_err(|e| e.to_string())?;
        self.reload();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids(names: &[&str]) -> Vec<String> { names.iter().map(|n| normal_id(n)).collect() }

    #[test] fn managed_layer_wins() {
        let policy = Policy::merge(&[json!({"shell": "allow", "apps": {"a": "allow", "b.exe": "allow"}}), json!({"shell": "deny", "apps": {"a": "deny"}})]).unwrap();
        assert_eq!(policy.shell, Rule::Deny);
        assert_eq!([policy.rule(&ids(&["a"])), policy.rule(&ids(&["B.EXE"])), policy.rule(&ids(&["c"]))], [Rule::Deny, Rule::Allow, Rule::Ask]);
    }
    #[test] fn sealed_apps_stay_blocked_under_any_of_their_names() {
        let policy = Policy::merge(&[json!({"defaultApp": "allow", "apps": {"keepassxc": "allow"}})]).unwrap();
        assert_eq!(policy.rule(&ids(&["KeePassXC.exe"])), Rule::Deny);
        assert_eq!(policy.rule(&ids(&["harmless", "bitwarden"])), Rule::Deny);
        assert_eq!(policy.view_rule(&ids(&["bitwarden"])), Rule::Deny);
    }
    #[test] fn claude_can_be_seen_but_not_operated() {
        let policy = Policy::merge(&[json!({"defaultApp": "allow", "apps": {"claude": "allow"}})]).unwrap();
        assert_eq!((policy.view_rule(&ids(&["claude"])), policy.rule(&ids(&["claude"]))), (Rule::Allow, Rule::Deny));
        assert_eq!(policy.view_rule(&ids(&["claude", "bitwarden"])), Rule::Deny);
    }
    #[test] fn full_access_needs_skills_and_commands() {
        let full = |layer| Policy::merge(&[json!({"fullAccess": true}), layer]).unwrap().starts_full();
        assert!(full(json!({})) && !full(json!({"shell": "deny"})) && !full(json!({"skills": false})) && !Policy::default().starts_full());
    }
    #[test] fn strictest_name_wins_and_bad_values_fail() {
        let policy = Policy::merge(&[json!({"apps": {"a": "allow", "b": "deny"}})]).unwrap();
        assert_eq!(policy.rule(&ids(&["a", "b"])), Rule::Deny);
        assert!(Policy::merge(&[json!({"shell": "maybe"})]).is_err() && Policy::merge(&[json!([])]).is_err());
    }
}
