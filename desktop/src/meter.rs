//! How full the chat is and how much of the Claude plan is used. Claude Code reports both; asking costs no quota.
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ContextUse { pub used: u64, /** Unknown until Claude finishes its first answer. */ pub window: Option<u64> }

impl ContextUse {
    pub fn share(&self) -> f32 { self.window.map_or(0.0, |w| (self.used as f32 / w.max(1) as f32).min(1.0)) }
    pub fn text(&self) -> String {
        match self.window { Some(w) => format!("{} / {} token", count(self.used), count(w)), None => format!("{} token", count(self.used)) }
    }
    /// Everything the last request sent plus the answer, because the answer is part of the next request.
    pub fn used(message: &Value) -> Option<u64> {
        let usage = &message["message"]["usage"];
        let total: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().filter_map(|k| usage[k].as_u64()).sum();
        (total > 0).then_some(total)
    }
    /// A result can list helper models too, so the chat's own model is looked up by name.
    pub fn window(result: &Value, model: Option<&str>) -> Option<u64> {
        let models = result["modelUsage"].as_object()?;
        let own = model.and_then(|m| models.get(m)).or_else(|| if models.len() == 1 { models.values().next() } else { None })?;
        own["contextWindow"].as_u64()
    }
}

fn count(tokens: u64) -> String {
    match tokens {
        0..1000 => tokens.to_string(),
        1000..1_000_000 => format!("{} bin", tokens / 1000),
        _ => format!("{:.1}", (tokens / 100_000) as f64 / 10.0).replace(".0", "").replace('.', ",") + " milyon",
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Window { share: f32, resets: Option<u64> }
impl Window {
    /// A window that has reset since the last report is empty again.
    pub fn now(&self) -> f32 { if self.resets.is_some_and(|r| r <= now()) { 0.0 } else { self.share.clamp(0.0, 1.0) } }
    pub fn resets_in(&self) -> Option<String> {
        let left = self.resets?.checked_sub(now())?;
        let (days, hours, minutes) = (left / 86400, left / 3600 % 24, left / 60 % 60);
        Some(if days > 0 { format!("{days} gün {hours} saat") } else if hours > 0 { format!("{hours} saat {minutes} dakika") } else { format!("{minutes} dakika") })
    }
}
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

#[derive(Clone, PartialEq, Debug)]
pub struct Limits { pub five_hours: Window, pub week: Option<Window> }

impl Limits {
    pub fn request() -> Value { json!({"type": "control_request", "request_id": "usage", "request": {"subtype": "get_usage"}}) }
    /// Two messages carry the same numbers: the answer to `request` (percent, ISO dates) and the event that comes with
    /// every turn (fractions, epoch seconds).
    pub fn read(message: &Value) -> Option<Limits> {
        let answer = &message["response"]["response"]["rate_limits"];
        let (source, scale) = if answer.is_object() { (answer, 100.0) } else { (&message["rate_limit_info"]["unifiedWindows"], 1.0) };
        Some(Limits { five_hours: window(&source["five_hour"], scale)?, week: window(&source["seven_day"], scale) })
    }
}
fn window(raw: &Value, scale: f64) -> Option<Window> {
    let resets = raw["resetsAt"].as_u64().or_else(|| raw["resets_at"].as_str().and_then(epoch));
    Some(Window { share: (raw["utilization"].as_f64()? / scale) as f32, resets })
}

/// "2026-12-22T09:00:00Z" or with an offset, to seconds since 1970.
fn epoch(text: &str) -> Option<u64> {
    let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let seconds = part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?;
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    u64::try_from(days * 86400 + seconds - offset(text)).ok()
}
fn offset(text: &str) -> i64 {
    let tail = &text[text.len().saturating_sub(6)..];
    let sign = match tail.chars().next() { Some('+') => 1, Some('-') if tail.contains(':') => -1, _ => return 0 };
    let number = |range| tail.get(range).and_then(|t: &str| t.parse::<i64>().ok()).unwrap_or(0);
    sign * (number(1..3) * 3600 + number(4..6) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reads_context() {
        let message = json!({"message": {"usage": {"input_tokens": 2, "cache_read_input_tokens": 78000, "output_tokens": 10}}});
        let result = json!({"modelUsage": {"opus": {"contextWindow": 1_000_000}, "haiku": {"contextWindow": 200_000}}});
        let using = ContextUse { used: ContextUse::used(&message).unwrap(), window: ContextUse::window(&result, Some("opus")) };
        assert_eq!(using.text(), "78 bin / 1 milyon token");
        assert_eq!(ContextUse::window(&result, None), None);
    }
    #[test] fn reads_both_limit_messages() {
        assert_eq!(epoch("2026-12-22T09:00:00Z"), Some(1_797_930_000));
        assert_eq!(epoch("2026-12-22T12:00:00+03:00"), epoch("2026-12-22T09:00:00.000+00:00"));
        let answer = json!({"response": {"response": {"rate_limits": {"five_hour": {"utilization": 28.0, "resets_at": "2099-01-01T00:00:00Z"}}}}});
        let event = json!({"rate_limit_info": {"unifiedWindows": {"five_hour": {"utilization": 0.5, "resetsAt": 5}, "seven_day": {"utilization": 0.83, "resetsAt": 4_000_000_000u64}}}});
        assert!((Limits::read(&answer).unwrap().five_hours.now() - 0.28).abs() < 0.001);
        let limits = Limits::read(&event).unwrap();
        assert!(limits.five_hours.now() == 0.0 && limits.week.unwrap().now() > 0.8 && Limits::read(&json!({})).is_none());
    }
}
