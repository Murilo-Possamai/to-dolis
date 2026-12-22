
use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::{fs, path::Path, path::PathBuf};

const MIN_AGE_SECS: i64 = 5 * 60;
const DEFAULT_BACKOFF_SECS: i64 = 15 * 60;
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub pct: f32,
    pub resets_at: Option<DateTime<Local>>,
}

#[derive(Debug, Default)]
pub struct Usage {
    pub session: Option<Window>,
    pub week: Option<Window>,
}
pub type QuotaError = String;

enum ClaudeError {
    RateLimited(Option<i64>),
    Other(QuotaError),
}

impl From<&str> for ClaudeError {
    fn from(key: &str) -> Self {
        ClaudeError::Other(key.into())
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
struct CachedWindow {
    pct: f32,
    resets_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct CacheEntry {
    fetched_at: i64,
    blocked_until: i64,
    session: Option<CachedWindow>,
    week: Option<CachedWindow>,
}

impl CacheEntry {
    fn usage(&self) -> Usage {
        let back = |w: Option<CachedWindow>| {
            w.map(|w| Window { pct: w.pct, resets_at: w.resets_at.and_then(|s| Local.timestamp_opt(s, 0).single()) })
        };
        Usage { session: back(self.session), week: back(self.week) }
    }

    fn store(&mut self, u: &Usage, now: i64) {
        let to = |w: Option<Window>| w.map(|w| CachedWindow { pct: w.pct, resets_at: w.resets_at.map(|d| d.timestamp()) });
        self.fetched_at = now;
        self.blocked_until = 0;
        self.session = to(u.session);
        self.week = to(u.week);
    }
    fn stale_or(&self, err: &str) -> Result<(Usage, Option<DateTime<Local>>), QuotaError> {
        match Local.timestamp_opt(self.fetched_at, 0).single().filter(|_| self.fetched_at > 0) {
            Some(at) => Ok((self.usage(), Some(at))),
            None => Err(err.into()),
        }
    }
}
pub fn fetch_cached(id: &str, home: &Path, cache_path: &Path) -> Result<(Usage, Option<DateTime<Local>>), QuotaError> {
    if id != "claude" {
        return fetch(id, home).map(|u| (u, None));
    }
    let now = Local::now().timestamp();
    let mut cache: HashMap<String, CacheEntry> = fs::read_to_string(cache_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let entry = cache.entry(id.to_string()).or_default();

    if entry.fetched_at > 0 && now - entry.fetched_at < MIN_AGE_SECS {
        return Ok((entry.usage(), None));
    }
    if now < entry.blocked_until {
        return entry.stale_or("quota.rate_limited");
    }

    let result = match claude(home) {
        Ok(u) => {
            entry.store(&u, now);
            Ok((u, None))
        }
        Err(ClaudeError::RateLimited(retry_after)) => {
            entry.blocked_until = now + retry_after.unwrap_or(DEFAULT_BACKOFF_SECS);
            entry.stale_or("quota.rate_limited")
        }
        Err(ClaudeError::Other(e)) => entry.stale_or(&e),
    };
    crate::data::write_json(cache_path, &cache);
    result
}

pub fn fetch(id: &str, home: &Path) -> Result<Usage, QuotaError> {
    match id {
        "claude" => claude(home).map_err(|e| match e {
            ClaudeError::RateLimited(_) => "quota.rate_limited".into(),
            ClaudeError::Other(e) => e,
        }),
        "codex" => codex(&home.join(".codex").join("sessions")),
        _ => Err("quota.no_data".into()),
    }
}
pub fn level(u: &Usage) -> &'static str {
    let max = [u.session, u.week].iter().flatten().map(|w| w.pct).fold(0.0, f32::max);
    if max >= 90.0 {
        "crit"
    } else if max >= 75.0 {
        "warn"
    } else {
        "ok"
    }
}

fn claude(home: &Path) -> Result<Usage, ClaudeError> {
    let raw = fs::read_to_string(home.join(".claude").join(".credentials.json")).map_err(|_| "quota.no_login")?;
    let creds: Value = serde_json::from_str(&raw).map_err(|_| "quota.no_login")?;
    let oauth = &creds["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().ok_or("quota.no_login")?;
    if oauth["expiresAt"].as_i64().is_some_and(|ms| ms < Local::now().timestamp_millis()) {
        return Err("quota.expired".into());
    }

    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let resp = agent
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .call()
        .map_err(|e| ClaudeError::Other(e.to_string()))?;
    let status = resp.status();
    if status.as_u16() == 429 {
        let retry_after = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok());
        return Err(ClaudeError::RateLimited(retry_after));
    }
    if !status.is_success() {
        return Err(ClaudeError::Other(format!("HTTP {}", status.as_u16())));
    }
    let body: Value = resp.into_body().read_json().map_err(|e| ClaudeError::Other(e.to_string()))?;
    Ok(parse_claude(&body))
}

pub fn parse_claude(body: &Value) -> Usage {
    let window = |key: &str| {
        let w = &body[key];
        Some(Window {
            pct: w["utilization"].as_f64()? as f32,
            resets_at: w["resets_at"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.with_timezone(&Local)),
        })
    };
    Usage { session: window("five_hour"), week: window("seven_day") }
}

fn codex(sessions: &Path) -> Result<Usage, QuotaError> {
    let latest = newest_jsonl(sessions).ok_or("quota.no_data")?;
    let content = fs::read_to_string(latest).map_err(|e| e.to_string())?;
    content
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|ev| parse_codex_event(&ev))
        .ok_or_else(|| "quota.no_data".into())
}

pub fn parse_codex_event(ev: &Value) -> Option<Usage> {
    let limits = ev["payload"]["rate_limits"].as_object()?;
    let at = ev["timestamp"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Local));
    let window = |key: &str| {
        let w = limits.get(key)?;
        let resets_at = w["resets_at"]
            .as_i64()
            .and_then(|s| Local.timestamp_opt(s, 0).single())
            .or_else(|| Some(at? + chrono::Duration::seconds(w["resets_in_seconds"].as_i64()?)));
        Some(Window { pct: w["used_percent"].as_f64()? as f32, resets_at })
    };
    Some(Usage { session: window("primary"), week: window("secondary") })
}
fn newest_jsonl(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "jsonl") {
                let modified = entry.metadata().and_then(|m| m.modified()).ok()?;
                if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                    best = Some((modified, path));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_avoids_network_and_serves_stale_when_blocked() {
        let dir = std::env::temp_dir().join(format!("to-dolis-quota-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("quota-cache.json");
        let home = dir.join("no-home");
        let now = Local::now().timestamp();
        let write = |fetched_at: i64, blocked_until: i64| {
            let entry = json!({ "claude": {
                "fetched_at": fetched_at, "blocked_until": blocked_until,
                "session": { "pct": 40.0, "resets_at": null }, "week": null,
            }});
            fs::write(&cache, entry.to_string()).unwrap();
        };
        write(now - 60, 0);
        let (u, stale) = fetch_cached("claude", &home, &cache).unwrap();
        assert_eq!((u.session.unwrap().pct, stale), (40.0, None));
        write(now - 3600, now + 600);
        let (_, stale) = fetch_cached("claude", &home, &cache).unwrap();
        assert_eq!(stale.unwrap().timestamp(), now - 3600);
        fs::remove_file(&cache).unwrap();
        assert_eq!(fetch_cached("claude", &home, &cache).unwrap_err(), "quota.no_login");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_claude_usage() {
        let u = parse_claude(&json!({
            "five_hour": { "utilization": 42.0, "resets_at": "2026-12-21T18:00:00+00:00" },
            "seven_day": { "utilization": 91.5, "resets_at": null },
        }));
        assert_eq!(u.session.unwrap().pct, 42.0);
        assert!(u.session.unwrap().resets_at.is_some());
        assert_eq!(u.week.unwrap().resets_at, None);
        assert_eq!(level(&u), "crit");
    }

    #[test]
    fn parses_codex_event_with_relative_reset() {
        let u = parse_codex_event(&json!({
            "timestamp": "2026-12-21T10:00:00Z",
            "payload": { "type": "token_count", "rate_limits": {
                "primary": { "used_percent": 80.0, "window_minutes": 300, "resets_in_seconds": 3600 },
                "secondary": { "used_percent": 10.0, "window_minutes": 10080, "resets_at": 1798000000 },
            }},
        }))
        .unwrap();
        let s = u.session.unwrap();
        assert_eq!(s.pct, 80.0);
        assert_eq!(s.resets_at.unwrap().to_utc().to_rfc3339(), "2026-12-21T11:00:00+00:00");
        assert_eq!(level(&u), "warn");
        assert!(parse_codex_event(&json!({ "payload": { "type": "message" } })).is_none());
    }
}
