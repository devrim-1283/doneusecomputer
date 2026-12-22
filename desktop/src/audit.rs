//! One JSON line per tool call, one file per day.
use crate::base::*;
use serde_json::{Value, json};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// Message bodies and typed text stay out unless the policy asks for them. Commands stay in: they are what an audit is for.
pub fn redact(args: &Value, keep_text: bool) -> Value {
    let mut args = args.clone();
    if keep_text { return args }
    for key in ["text", "question"] {
        if let Some(text) = args[key].as_str() { args[key] = json!(format!("<{} characters>", text.chars().count())) }
    }
    args
}

pub fn write(mut entry: Value) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let day = date(seconds);
    entry["time"] = json!(format!("{day}T{:02}:{:02}:{:02}Z", seconds / 3600 % 24, seconds / 60 % 60, seconds % 60));
    let file = std::fs::OpenOptions::new().create(true).append(true).open(audit_dir().join(format!("{day}.jsonl")));
    if let Err(e) = file.and_then(|mut f| f.write_all(&json_line(&entry))) { eprintln!("usecomputer: the audit log is not writable: {e}") }
}

pub fn purge(days: u64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let limit = date(now.saturating_sub(days * 86400));
    for entry in std::fs::read_dir(audit_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_suffix(".jsonl").is_some_and(|day| day < limit.as_str()) { let _ = std::fs::remove_file(entry.path()); }
    }
}

/// The UTC day as yyyy-mm-dd.
fn date(seconds: u64) -> String {
    let z = (seconds / 86400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{month:02}-{day:02}", yoe + era * 400 + (month <= 2) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hides_typed_text() {
        assert_eq!(redact(&json!({"text": "gizli", "x": 1}), false), json!({"text": "<5 characters>", "x": 1}));
        assert_eq!(redact(&json!({"text": "a"}), true)["text"], "a");
    }
    #[test] fn knows_the_day() { assert_eq!((date(1_797_930_000).as_str(), date(951_782_400).as_str()), ("2026-12-22", "2000-02-29")) }
}
