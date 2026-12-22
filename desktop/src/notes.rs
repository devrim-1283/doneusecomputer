//! Markdown notes the agent keeps between tasks. It writes only into its own folder. If a vault is set (an Obsidian
//! vault, for example), it can read every note there as well.
use crate::base::*;
use crate::policy::Policy;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_LENGTH: usize = 8000;
const INDEX: &str = "MEMORY.md";

pub struct Notes { folder: PathBuf, root: PathBuf }
pub struct Hit { pub path: String, pub line: String }

impl Notes {
    pub fn new(policy: &Policy) -> Self {
        let folder = policy.notes_folder.as_deref().map(expand).unwrap_or_else(|| state_dir().join("notes"));
        Self::at(folder, policy.notes_vault.as_deref().map(expand))
    }
    fn at(folder: PathBuf, vault: Option<PathBuf>) -> Self {
        let _ = fs::create_dir_all(&folder);
        let folder = real(&folder);
        Notes { root: vault.map(|v| real(&v)).unwrap_or_else(|| folder.clone()), folder }
    }

    /// The list of its own notes, given to the built-in agent at the start.
    pub fn overview(&self) -> String {
        let text = fs::read_to_string(self.folder.join(INDEX)).unwrap_or_default();
        first(&text.lines().filter(|l| l.starts_with("- ")).collect::<Vec<_>>().join("\n"), 6000)
    }

    pub fn read(&self, path: &str) -> Res<String> {
        let name = if path.ends_with(".md") { path.to_string() } else { format!("{path}.md") };
        let file = [self.folder.join(&name), self.root.join(&name)].iter().filter_map(|f| fs::canonicalize(f).ok()).find(|f| self.is_inside(f));
        let file = file.ok_or_else(|| format!("No note at {path}. Use a path from notes_search."))?;
        Ok(clip(&fs::read_to_string(file).map_err(|e| e.to_string())?, 30_000))
    }
    fn is_inside(&self, file: &Path) -> bool {
        [&self.root, &self.folder].iter().filter_map(|base| file.strip_prefix(base).ok())
            .any(|rest| !rest.components().any(|part| part.as_os_str().to_string_lossy().starts_with('.')))
    }

    /// Ranks notes by how many words they contain. A word in the file name counts more, and so does our own folder.
    // ponytail: reads every note per search. Fine for a few thousand notes; build an index if it gets slow.
    pub fn search(&self, query: &str) -> Vec<Hit> {
        let folded = fold(query);
        let words: BTreeSet<&str> = folded.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 1).collect();
        let mut files = BTreeSet::new();
        for base in [&self.root, &self.folder] { collect(base, &mut files) }
        let mut hits: Vec<(usize, Hit)> = files.iter().filter_map(|file| {
            let text = fs::read_to_string(file).ok()?;
            let score = self.score(file, &text, &words)?;
            Some((score, Hit { path: self.relative(file), line: summary(&text, &words) }))
        }).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        hits.into_iter().take(8).map(|(_, hit)| hit).collect()
    }
    fn score(&self, file: &Path, text: &str, words: &BTreeSet<&str>) -> Option<usize> {
        let name = fold(&file.file_name()?.to_string_lossy());
        let body = fold(text);
        let points: usize = words.iter().map(|w| 3 * name.contains(w) as usize + 2 * body.contains(w) as usize).sum();
        (points > 0).then(|| points + 2 * file.starts_with(&self.folder) as usize)
    }
    fn relative(&self, file: &Path) -> String {
        let path = file.strip_prefix(&self.root).map(Path::to_path_buf).unwrap_or_else(|_| file.file_name().map(PathBuf::from).unwrap_or_default());
        path.to_string_lossy().replace('\\', "/")
    }

    /// Refuses to replace a note unless told to, so a new note cannot silently erase an old one.
    pub fn write(&self, name: &str, about: &str, text: &str, replace: bool) -> Res<String> {
        let slug = slug(name);
        if slug.is_empty() || slug == "memory" { return Err("The note needs a name with letters.".into()) }
        if text.chars().count() > MAX_LENGTH { return Err(format!("Too long. Keep a note under {MAX_LENGTH} characters.")) }
        let file = self.folder.join(format!("{slug}.md"));
        if !replace && file.exists() { return Err(format!("{slug} exists. Read it, then write the merged text with replace: true.")) }
        let about = about.lines().collect::<Vec<_>>().join(" ");
        let quoted = about.replace('\\', "\\\\").replace('"', "\\\"");
        let link = self.relative(&self.folder.join(INDEX)).replace(".md", "");
        let links = if text.contains("[[") { String::new() } else { format!("\n\nİlgili: [[{link}|usecomputer]]") };
        let note = format!("---\nname: {slug}\ndescription: \"{quoted}\"\nmetadata:\n  type: reference\n  source: usecomputer\n---\n\n{text}{links}\n");
        fs::write(&file, note).map_err(|e| e.to_string())?;
        self.update_index(&slug, &about)?;
        Ok(self.relative(&file))
    }
    fn update_index(&self, slug: &str, about: &str) -> Res<()> {
        let file = self.folder.join(INDEX);
        // An index that exists but cannot be read must not be replaced by an empty one.
        let old = if file.exists() { fs::read_to_string(&file).map_err(|e| e.to_string())? } else { "# usecomputer\n".into() };
        let mut lines: Vec<String> = old.trim_end().lines().map(str::to_string).collect();
        let entry = format!("- [{slug}]({slug}.md): {about}");
        match lines.iter().position(|l| l.contains(&format!("]({slug}.md)"))) { Some(row) => lines[row] = entry, None => lines.push(entry) }
        fs::write(file, lines.join("\n") + "\n").map_err(|e| e.to_string())
    }
}

fn real(path: &Path) -> PathBuf { fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) }

/// Follows no symlinked folders, so a loop cannot hang the search.
fn collect(folder: &Path, files: &mut BTreeSet<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') { continue }
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) { collect(&path, files) }
        else if path.extension().is_some_and(|e| e == "md") { files.insert(path); }
    }
}
/// The note's description, else the first line with one of the words.
fn summary(text: &str, words: &BTreeSet<&str>) -> String {
    let line = text.lines().take(12).find(|l| l.starts_with("description:"))
        .or_else(|| text.lines().find(|l| words.iter().any(|w| fold(l).contains(w))));
    first(line.unwrap_or(""), 240)
}
fn slug(name: &str) -> String {
    let folded = fold(name);
    let parts: Vec<&str> = folded.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect();
    first(&parts.join("-"), 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("usecomputer-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }
    #[test] fn writes_finds_and_indexes() {
        let base = folder("write");
        let notes = Notes::at(base.join("own"), None);
        assert_eq!(notes.write("WhatsApp Kısayolları", "Arama \"kutusu\"", "Ctrl+F", false).unwrap(), "whatsapp-kisayollari.md");
        assert!(notes.write("whatsapp kisayollari", "x", "y", false).is_err());
        assert!(notes.write("whatsapp kisayollari", "Yeni", "y", true).is_ok());
        assert_eq!(notes.search("kısayol whatsapp")[0].path, "whatsapp-kisayollari.md");
        assert_eq!(notes.overview(), "- [whatsapp-kisayollari](whatsapp-kisayollari.md): Yeni");
        fs::remove_dir_all(base).unwrap();
    }
    #[test] fn reads_the_vault_but_nothing_outside() {
        let base = folder("vault");
        fs::create_dir_all(base.join("vault/.hidden")).unwrap();
        for file in ["vault/a.md", "vault/.hidden/b.md", "secret.md"] { fs::write(base.join(file), "metin").unwrap() }
        let notes = Notes::at(base.join("vault/own"), Some(base.join("vault")));
        assert!(notes.read("a").is_ok());
        assert!(notes.read("../secret").is_err() && notes.read("../../secret").is_err() && notes.read(".hidden/b").is_err());
        assert_eq!(notes.search("metin").len(), 1);
        fs::remove_dir_all(base).unwrap();
    }
}
