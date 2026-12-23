//! What the tools need from the operating system. `os` is the one implementation for the system it is built for.
use crate::base::*;
use crate::policy::normal_id;

#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
pub mod os;
#[cfg(windows)]
#[path = "windows.rs"]
pub mod os;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }
impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn overlap(&self, other: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (w, h) = ((self.x + self.w).min(other.x + other.w) - x, (self.y + self.h).min(other.y + other.h) - y);
        (w > 0 && h > 0).then_some(Rect { x, y, w, h })
    }
}

/// A visible window. `ids` are the names the policy knows its app by, best one first.
#[derive(Clone, Debug, Default)]
pub struct Window { pub id: u64, pub pid: u32, pub ids: Vec<String>, pub name: String, pub title: String, pub rect: Rect, pub own: bool }

impl Window {
    /// Accepts the shown name, the program name, or the last part of an id ("org.gnome.TextEditor").
    pub fn matches(&self, name: &str) -> bool { same_app(&self.ids, &self.name, name) }
}
pub fn same_app(ids: &[String], shown: &str, name: &str) -> bool {
    let wanted = normal_id(&fold(name));
    let plain = |text: &str| text.replace([' ', '-', '_'], "");
    fold(shown) == wanted || ids.iter().any(|id| {
        let id = fold(id);
        id == wanted || plain(&id) == plain(&wanted) || id.rsplit('.').next() == Some(&wanted)
    })
}

/// An installed app that can be started.
#[derive(Clone, Debug, Default)]
pub struct App { pub ids: Vec<String>, pub name: String, pub launch: String }

pub struct Element { pub role: String, pub label: String, pub value: String, pub rect: Rect, pub focused: bool }
impl Element {
    pub fn fits(&self, query: Option<&str>) -> bool {
        let Some(query) = query.filter(|q| !q.is_empty()).map(fold) else { return true };
        [&self.label, &self.value, &self.role].iter().any(|text| fold(text).contains(&query))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button { Left, Right, Middle }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modifier { Ctrl, Shift, Alt, Super }
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Key { Named(&'static str), Char(char) }
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stroke { pub modifiers: Vec<Modifier>, pub key: Key }

const NAMED: &[&str] = &["return", "tab", "space", "backspace", "delete", "insert", "esc", "left", "right", "up", "down", "home", "end",
                         "pageup", "pagedown", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12"];

pub fn modifier(name: &str) -> Res<Modifier> {
    match name.to_lowercase().as_str() {
        "ctrl" | "control" => Ok(Modifier::Ctrl),
        "shift" => Ok(Modifier::Shift),
        "alt" | "option" => Ok(Modifier::Alt),
        "super" | "win" | "cmd" | "meta" => Ok(Modifier::Super),
        _ => Err(format!("Unknown modifier: {name}")),
    }
}

impl Stroke {
    /// "ctrl+shift+t", "return", "ctrl++".
    pub fn parse(text: &str) -> Res<Stroke> {
        let (rest, key) = if text == "+" { ("", "+") }
            else if let Some(rest) = text.strip_suffix("++") { (rest, "+") }
            else { text.rsplit_once('+').unwrap_or(("", text)) };
        let modifiers = rest.split('+').filter(|part| !part.is_empty()).map(modifier).collect::<Res<Vec<_>>>()?;
        Ok(Stroke { modifiers, key: Self::key(key)? })
    }
    fn key(text: &str) -> Res<Key> {
        let name = text.to_lowercase();
        let name = match name.as_str() { "enter" => "return", "escape" => "esc", "forwarddelete" | "del" => "delete", other => other };
        if let Some(named) = NAMED.iter().find(|n| **n == name) { return Ok(Key::Named(named)) }
        let mut characters = name.chars();
        match (characters.next(), characters.next()) {
            (Some(one), None) => Ok(Key::Char(one)),
            _ => Err(format!("Unknown key: {text}. Use `type` for text.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn parses_shortcuts() {
        assert_eq!(Stroke::parse("Ctrl+Shift+t").unwrap(), Stroke { modifiers: vec![Modifier::Ctrl, Modifier::Shift], key: Key::Char('t') });
        assert_eq!(Stroke::parse("enter").unwrap().key, Key::Named("return"));
        assert_eq!(Stroke::parse("ctrl++").unwrap(), Stroke { modifiers: vec![Modifier::Ctrl], key: Key::Char('+') });
        assert_eq!(Stroke::parse("+").unwrap().key, Key::Char('+'));
        for bad in ["", "ctrl+", "hyper+a", "abc"] { assert!(Stroke::parse(bad).is_err(), "{bad}") }
    }
    #[test] fn finds_apps_by_any_name() {
        let window = Window { ids: vec!["org.gnome.texteditor".into(), "gnome-text-editor".into()], name: "Metin Düzenleyici".into(), ..Window::default() };
        for name in ["TextEditor", "gnome text editor", "metin duzenleyici", "org.gnome.TextEditor"] { assert!(window.matches(name), "{name}") }
        assert!(!window.matches("editor"));
    }
    #[test] fn overlaps() {
        let a = Rect { x: 0, y: 0, w: 10, h: 10 };
        assert_eq!(a.overlap(&Rect { x: 5, y: -5, w: 10, h: 10 }), Some(Rect { x: 5, y: 0, w: 5, h: 5 }));
        assert!(a.overlap(&Rect { x: 10, y: 0, w: 5, h: 5 }).is_none() && a.contains(9, 9) && !a.contains(10, 0));
    }
}
