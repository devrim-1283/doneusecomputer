//! A "/name" the user can write in the chat box: a few of our own, and every skill Claude Code knows.
use crate::base::fold;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { NewChat, Compact, Skill }

#[derive(Clone, PartialEq, Debug)]
pub struct SlashCommand { pub name: String, pub about: String, pub hint: String, pub kind: Kind }

pub fn local() -> Vec<SlashCommand> {
    [("new", "Yeni sohbet başlatır", Kind::NewChat), ("clear", "Sohbeti ve hafızasını temizler", Kind::NewChat),
     ("compact", "Uzayan sohbeti özetleyip yer açar", Kind::Compact)]
        .map(|(name, about, kind)| SlashCommand { name: name.into(), about: about.into(), hint: String::new(), kind }).into()
}

pub fn request() -> Value { json!({"type": "control_request", "request_id": "commands", "request": {"subtype": "initialize"}}) }

/// Reads Claude Code's answer to `request`. Its built-in commands are for a terminal and are left out.
pub fn list(message: &Value) -> Option<Vec<SlashCommand>> {
    let raw = message["response"]["response"]["commands"].as_array()?;
    let mut commands = local();
    let mut skills: Vec<_> = raw.iter().filter_map(skill).filter(|s| !commands.iter().any(|c| c.name == s.name)).collect();
    // The user's own skills first, then those of plugins ("plugin:skill").
    skills.sort_by_key(|s| (s.name.contains(':'), s.name.clone()));
    commands.extend(skills);
    Some(commands)
}

fn skill(raw: &Value) -> Option<SlashCommand> {
    if raw["builtin"] == true { return None }
    let about = raw["description"].as_str().unwrap_or("");
    let about = raw["descriptionEnding"].as_str().and_then(|end| about.strip_suffix(end)).unwrap_or(about);
    Some(SlashCommand { name: raw["name"].as_str()?.into(), about: about.into(), hint: raw["argumentHint"].as_str().unwrap_or("").into(), kind: Kind::Skill })
}

#[derive(PartialEq, Debug)]
pub enum Reading { Text, Unknown(String), Command(SlashCommand, String) }

/// "/home/me/file" is a path and stays ordinary text.
pub fn read(text: &str, commands: &[SlashCommand]) -> Reading {
    let Some(token) = token(text) else { return Reading::Text };
    let wanted = fold(token);
    match commands.iter().find(|c| fold(&c.name) == wanted) {
        Some(command) => Reading::Command(command.clone(), text[1 + token.len()..].trim().into()),
        None => Reading::Unknown(token.into()),
    }
}

/// The name after the slash, without the slash.
pub fn token(text: &str) -> Option<&str> {
    let token = text.strip_prefix('/')?.split(char::is_whitespace).next()?;
    (!token.is_empty() && token.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c))).then_some(token)
}

/// What to offer while the user writes. A skill's bare name ("günaydın") is offered too, but never run by itself.
pub fn suggestions(text: &str, commands: &[SlashCommand]) -> Vec<SlashCommand> {
    if text == "/" { return commands.to_vec() }
    let Some(token) = token(text) else {
        let bare = fold(text.trim());
        return commands.iter().filter(|c| bare.len() > 2 && c.kind == Kind::Skill && fold(&c.name) == bare).cloned().collect();
    };
    if text.contains(char::is_whitespace) { return Vec::new() }
    let wanted = fold(token);
    let starts = |c: &&SlashCommand| { let name = fold(&c.name); name.starts_with(&wanted) || name.split(':').any(|part| part.starts_with(&wanted)) };
    let later = commands.iter().filter(|c| !starts(c) && fold(&c.name).contains(&wanted));
    commands.iter().filter(starts).chain(later).cloned().collect()
}

/// The hooks of one turn, shown as a single line that counts up.
#[derive(Default, Clone)]
pub struct HookCount { events: Vec<(String, usize)>, failures: usize }

impl HookCount {
    /// Returns false for messages that are not about hooks.
    pub fn add(&mut self, message: &Value) -> bool {
        match message["subtype"].as_str() {
            Some("hook_started") => {
                let name = message["hook_event"].as_str().unwrap_or("?");
                match self.events.iter_mut().find(|e| e.0 == name) { Some(event) => event.1 += 1, None => self.events.push((name.into(), 1)) }
                true
            }
            Some("hook_response") => { self.failures += (message["outcome"] == "error") as usize; true }
            _ => false,
        }
    }
    pub fn text(&self) -> String {
        let list: Vec<String> = self.events.iter().map(|(name, count)| format!("{name} {count}")).collect();
        let failures = if self.failures > 0 { format!(", {} hata", self.failures) } else { String::new() };
        format!("Hook: {}{failures}", list.join(", "))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn sample() -> Vec<SlashCommand> {
        list(&json!({"response": {"response": {"commands": [
            {"name": "gunaydin", "description": "Sabah brifingi (user)", "descriptionEnding": " (user)", "argumentHint": "[gün]"},
            {"name": "data:analyze", "description": "Answer data questions"},
            {"name": "clear", "description": "x", "builtin": true}, {"name": "config", "description": "x", "builtin": true}]}}})).unwrap()
    }
    fn names(list: Vec<SlashCommand>) -> Vec<String> { list.into_iter().map(|c| c.name).collect() }

    #[test] fn lists_skills_without_terminal_commands() {
        let commands = sample();
        assert_eq!((commands[3].about.as_str(), commands[3].hint.as_str()), ("Sabah brifingi", "[gün]"));
        assert_eq!(names(commands), ["new", "clear", "compact", "gunaydin", "data:analyze"]);
        assert!(list(&json!({"type": "result"})).is_none());
    }
    #[test] fn reads_commands_but_leaves_paths_alone() {
        let commands = sample();
        assert_eq!(read("/Günaydın 3", &commands), Reading::Command(commands[3].clone(), "3".into()));
        assert_eq!(read("/yok", &commands), Reading::Unknown("yok".into()));
        for text in ["/home/devrim/a.txt dosyasını aç", "günaydın", "/", "/ merhaba"] { assert_eq!(read(text, &commands), Reading::Text) }
    }
    #[test] fn suggests_while_writing() {
        let commands = sample();
        assert_eq!(suggestions("/", &commands).len(), 5);
        assert_eq!(names(suggestions("/gün", &commands)), ["gunaydin"]);
        assert_eq!(names(suggestions("/ana", &commands)), ["data:analyze"]);
        assert_eq!(names(suggestions("Günaydın", &commands)), ["gunaydin"]);
        assert!(suggestions("/gunaydin 3", &commands).is_empty() && suggestions("günaydın nasılsın", &commands).is_empty());
    }
    #[test] fn counts_hooks() {
        let mut hooks = HookCount::default();
        let started = json!({"subtype": "hook_started", "hook_event": "Stop"});
        assert!(hooks.add(&started) && hooks.add(&started) && hooks.add(&json!({"subtype": "hook_response", "outcome": "error"})));
        assert!(!hooks.add(&json!({"subtype": "init"})) && hooks.text() == "Hook: Stop 2, 1 hata");
    }
}
