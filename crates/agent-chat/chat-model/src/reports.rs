// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/info_cards.rs (what reads the reports).
//! Reading the reports agents give about themselves, each in its own shape.

use serde_json::Value;

/// "178.7k", "1M", "32".
pub fn tokens(n: f64) -> String {
    let trim = |s: String| s.trim_end_matches(".0").to_owned();
    if n >= 1_000_000. {
        format!("{}M", trim(format!("{:.1}", n / 1_000_000.)))
    } else if n >= 1_000. {
        format!("{}k", trim(format!("{:.1}", n / 1_000.)))
    } else {
        format!("{}", n as i64)
    }
}

/// "Sat 6:00 AM" (within the week), else "Nov 21, 6:00 AM".
pub fn local_time(at: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::Local;
    let local = at.with_timezone(&Local);
    let days = (local - Local::now()).num_days();
    if local.date_naive() == Local::now().date_naive() {
        local.format("%-I:%M %p").to_string()
    } else if (0..6).contains(&days) {
        local.format("%a %-I:%M %p").to_string()
    } else {
        local.format("%b %-d, %-I:%M %p").to_string()
    }
}

/// [`local_time`] of an RFC 3339 time.
pub fn reset_time(iso: &str) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    Some(local_time(at.with_timezone(&chrono::Utc)))
}

/// [`local_time`] of a Unix time in seconds.
pub fn reset_unix(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0).map(local_time)
}

/// [`local_time`] of a Unix time in milliseconds.
pub fn local_time_ms(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms).map(local_time)
}

/// When the user wrote the message `item`, as [`local_time`] says it.
pub fn time_written(item: &loft_protocol::Item) -> Option<String> {
    local_time_ms(item.started_at_ms.unwrap_or(item.updated_at_ms))
}

/// What the end of the completed `turn` says: when it was, as [`local_time`] says it.
pub fn completed_label(turn: &loft_protocol::Turn) -> String {
    turn.ended_at_ms.and_then(local_time_ms).unwrap_or_else(|| "Done".to_owned())
}

/// The number at `key`, else 0.
pub fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.)
}

/// The text at `key`, unless empty.
pub fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The list at the JSON pointer `path`, else none.
pub fn arr<'a>(v: &'a Value, path: &str) -> Vec<&'a Value> {
    v.pointer(path)
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

/// What a limit over this many minutes is called.
pub fn window_label(mins: f64) -> String {
    match mins as i64 {
        300 => "5-hour limit".into(),
        10080 => "Weekly limit".into(),
        m if m % 1440 == 0 => format!("{}-day limit", m / 1440),
        m if m % 60 == 0 => format!("{}-hour limit", m / 60),
        m => format!("{m}-minute limit"),
    }
}

/// One of Antigravity's quotas.
pub struct AntigravityBucket {
    pub label: String,
    pub reset: Option<String>,
    pub remaining_pct: f32,
    pub warn: bool,
    pub weekly: bool,
}

/// The quotas in use of one group of models, the shortest first.
pub fn antigravity_group_buckets(
    group_name: Option<&str>,
    buckets: &[&Value],
) -> Vec<AntigravityBucket> {
    // Show 5-hour limits before weekly limits (matching Claude and Codex).
    let mut ordered: Vec<&Value> = buckets.to_vec();
    ordered.sort_by_key(|b| match text(b, "window") {
        Some("5h") => 0,
        Some("weekly") => 1,
        _ => 2,
    });
    let mut out = Vec::new();
    for b in ordered {
        if b.get("disabled").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(remaining) = b.get("remaining_fraction").and_then(Value::as_f64) else {
            continue;
        };
        if !remaining.is_finite() {
            continue;
        }
        let id = text(b, "id").unwrap_or("");
        let family = if id.starts_with("gemini-argon-") {
            group_name.unwrap_or("Gemini Argon")
        } else if id.starts_with("gemini-carbon-") {
            group_name.unwrap_or("Gemini Carbon")
        } else if id.starts_with("gemini-") {
            "Gemini"
        } else if id.starts_with("3p-") {
            "Claude & GPT"
        } else {
            group_name.unwrap_or(id)
        };
        let span = match text(b, "window") {
            Some("5h") => "5-hour",
            Some("weekly") => "Weekly",
            _ => text(b, "name").unwrap_or("Quota"),
        };
        let label = if family.is_empty() {
            span.to_owned()
        } else {
            format!("{family} · {span}")
        };
        let remaining_pct = (remaining.clamp(0., 1.) * 100.) as f32;
        // Untouched buckets report a rolling placeholder reset `now + window`
        // with no description; hide it until some quota is used.
        let untouched = remaining >= 1. && text(b, "description").is_none();
        let reset = (!untouched)
            .then(|| text(b, "reset_time").and_then(reset_time))
            .flatten();
        out.push(AntigravityBucket {
            label,
            reset,
            remaining_pct,
            warn: remaining_pct <= 20.,
            weekly: text(b, "window") == Some("weekly"),
        });
    }
    out
}

/// The quotas in use, of every group.
pub fn antigravity_buckets(info: &Value) -> Vec<AntigravityBucket> {
    let mut out = Vec::new();
    for group in arr(info, "/command/data/groups") {
        let name = text(group, "name").map(str::trim).filter(|s| !s.is_empty());
        let buckets = arr(group, "/buckets");
        out.extend(antigravity_group_buckets(name, &buckets));
    }
    out
}
