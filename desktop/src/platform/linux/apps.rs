//! Installed apps, read from their desktop entries. The same on every display server.
use crate::base::*;
use crate::platform::{App, same_app};
use crate::policy::normal_id;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

struct Entry { app: App, terminal: bool }

fn entries() -> &'static Vec<Entry> {
    static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(read_entries);
    &ENTRIES
}
fn read_entries() -> Vec<Entry> {
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut folders = vec![user_home().join(".local/share"), PathBuf::from("/var/lib/flatpak/exports/share"), user_home().join(".local/share/flatpak/exports/share"), PathBuf::from("/var/lib/snapd/desktop")];
    folders.extend(shared.split(':').map(PathBuf::from));
    let mut seen = HashSet::new();
    let files = folders.iter().flat_map(|f| std::fs::read_dir(f.join("applications")).into_iter().flatten().flatten());
    files.map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop") && seen.insert(p.file_name().map(|n| n.to_owned())))
        .filter_map(|path| read_entry(&path)).collect()
}
fn read_entry(path: &Path) -> Option<Entry> {
    let text = std::fs::read_to_string(path).ok()?;
    let fields: HashMap<&str, &str> = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    if fields.get("NoDisplay") == Some(&"true") || fields.get("Hidden") == Some(&"true") { return None }
    let launch = fields.get("Exec")?.to_string();
    let program = launch.split_whitespace().find(|w| !w.contains('=') && *w != "env")?.trim_matches('"');
    let language = std::env::var("LANG").unwrap_or_default();
    let localized = format!("Name[{}]", language.split(['_', '.']).next().unwrap_or(""));
    let name = fields.get(localized.as_str()).or(fields.get("Name"))?.to_string();
    let mut ids = vec![normal_id(&path.file_stem()?.to_string_lossy())];
    ids.extend(fields.get("StartupWMClass").map(|c| normal_id(c)));
    ids.extend(Path::new(program).file_name().map(|n| normal_id(&n.to_string_lossy())).filter(|p| !["flatpak", "snap", "sh", "bash", "python3"].contains(&p.as_str())));
    ids.dedup();
    if let Some(plain) = fields.get("Name").filter(|n| **n != name) { ids.push(normal_id(plain)) }
    Some(Entry { app: App { ids, name, launch }, terminal: fields.get("Terminal") == Some(&"true") })
}

pub fn find_app(name: &str) -> Option<App> {
    let entries = read_entries();
    if let Some(entry) = best(&entries, |app| same_app(&app.ids, &app.name, name), &[normal_id(name)]) { return Some(entry.with_terminal()) }
    let path = std::env::var_os("PATH")?;
    let program = std::env::split_paths(&path).map(|f| f.join(name)).find(|p| !name.contains('/') && p.is_file())?;
    Some(App { ids: vec![normal_id(name)], name: name.into(), launch: format!("\"{}\"", program.display()) })
}
/// The ids and the name of the app behind a window, from its classes, best one first, and its program. Interpreters are
/// left out, because they say nothing about the app.
pub fn identify(classes: &[String], pid: u32) -> (Vec<String>, String) {
    let mut ids: Vec<String> = classes.iter().map(|c| normal_id(c)).collect();
    let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|p| p.file_name().map(|n| normal_id(&n.to_string_lossy())));
    ids.extend(program.filter(|p| !["python", "perl", "bash", "sh", "electron", "java", "node", "gjs"].iter().any(|i| p.starts_with(i))));
    ids.dedup();
    if ids.is_empty() { ids.push("unknown".into()) }
    let name = shown_name(&ids).or_else(|| classes.first().cloned()).unwrap_or_else(|| ids[0].clone());
    (ids, name)
}

/// The shown name of the installed app that a window with these ids belongs to.
pub fn shown_name(ids: &[String]) -> Option<String> { name_among(entries(), ids) }
fn name_among(entries: &[Entry], ids: &[String]) -> Option<String> {
    best(entries, |app| app.ids.iter().any(|id| ids.contains(id)), ids).map(|e| e.app.name.clone())
}
/// One program can have several entries, for example one for its settings. The one named after it, then the plainest, wins.
fn best<'a>(entries: &'a [Entry], fits: impl Fn(&App) -> bool, wanted: &[String]) -> Option<&'a Entry> {
    entries.iter().filter(|e| fits(&e.app)).min_by_key(|e| (!wanted.contains(&e.app.ids[0]), e.app.launch.len()))
}
impl Entry {
    fn with_terminal(&self) -> App {
        let launch = if self.terminal { format!("x-terminal-emulator -e {}", self.app.launch) } else { self.app.launch.clone() };
        App { launch, ..self.app.clone() }
    }
}

pub fn launch(app: &App, target: Option<&str>) -> Res<()> {
    let mut words = split_command(&app.launch);
    let takes_file = words.iter().any(|w| ["%f", "%F", "%u", "%U"].contains(&w.as_str()));
    words = words.into_iter().filter_map(|word| match word.as_str() {
        "%f" | "%F" | "%u" | "%U" => target.map(str::to_string),
        w if w.starts_with('%') => None,
        _ => Some(word),
    }).collect();
    if let (Some(target), false) = (target, takes_file) { words.push(target.into()) }
    let (program, arguments) = words.split_first().ok_or("That app has no start command.")?;
    debug!("apps", "starting {program} for {:?}, with a target: {}", app.ids, target.is_some());
    let mut command = std::process::Command::new(program);
    command.args(arguments).current_dir(user_home()).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = crate::shell::quiet(&mut command).spawn().map_err(|e| format!("{} did not start: {e}", app.name))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
/// Splits like a shell, with double quotes and backslashes only, as the desktop entry format says.
fn split_command(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), None::<String>, false);
    let mut characters = text.chars();
    while let Some(c) = characters.next() {
        if c.is_whitespace() && !quoted { words.extend(word.take()); continue }
        let word = word.get_or_insert_default();
        match c { '"' => quoted = !quoted, '\\' => word.extend(characters.next()), c => word.push(c) }
    }
    words.extend(word);
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(ids: &[&str], name: &str, launch: &str) -> Entry {
        Entry { app: App { ids: ids.iter().map(|i| i.to_string()).collect(), name: name.into(), launch: launch.into() }, terminal: false }
    }
    fn ids(names: &[&str]) -> Vec<String> { names.iter().map(|n| n.to_string()).collect() }

    #[test] fn names_a_window_after_its_app() {
        // The settings entry shares the program with the app itself and comes first in the folder.
        let entries = [entry(&["files-settings", "files"], "Files Settings", "files --settings"), entry(&["files"], "Files", "files %U")];
        assert_eq!(name_among(&entries, &ids(&["files"])).as_deref(), Some("Files"));
        // A window can carry its class and its program; either one is enough.
        assert_eq!(name_among(&entries, &ids(&["org.example.window", "files"])).as_deref(), Some("Files"));
        assert_eq!(name_among(&entries, &ids(&["file"])), None);
        assert_eq!(name_among(&entries, &[]), None);
    }
    #[test] fn reads_desktop_entries() {
        let folder = std::env::temp_dir().join(format!("usecomputer-entries-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let read = |name: &str, text: &str| { let path = folder.join(name); std::fs::write(&path, text).unwrap(); read_entry(&path) };
        let shown = read("org.example.Notes.desktop", "[Desktop Entry]\nName=Notes\nExec=env A=1 /opt/notes/notes-bin %U\nStartupWMClass=NotesWindow\nTerminal=true\n[Desktop Action new]\nName=New\nExec=other\n");
        let hidden = read("hidden.desktop", "[Desktop Entry]\nName=Hidden\nExec=hidden\nNoDisplay=true\n");
        let broken = read("broken.desktop", "[Desktop Entry]\nName=No command\n");
        std::fs::remove_dir_all(&folder).unwrap();
        let shown = shown.unwrap();
        assert_eq!((shown.app.name.as_str(), shown.app.launch.as_str(), shown.terminal), ("Notes", "env A=1 /opt/notes/notes-bin %U", true));
        assert_eq!(shown.app.ids, ["org.example.Notes", "NotesWindow", "notes-bin"].map(normal_id));
        assert!(hidden.is_none() && broken.is_none());
    }
    #[test] fn splits_start_commands() {
        assert_eq!(split_command(r#"env A=1 "/opt/My App/run" --name "" %U"#), ["env", "A=1", "/opt/My App/run", "--name", "", "%U"]);
    }
}
