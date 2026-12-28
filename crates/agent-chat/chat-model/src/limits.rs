//! An agent's plan limits (`Request::PlanLimits`), each agent's own report read into one shape.

use loft_protocol::LimitReset;
use serde_json::Value;

use crate::reports::{antigravity_buckets, arr, num, reset_time, reset_unix, text, window_label};

/// How much of a limit is used, in percent, before it is worth a warning.
const WARN_FROM: f32 = 80.;

/// The shortest window shown among the weekly limits, in minutes.
const WEEK_MINUTES: f64 = 7. * 24. * 60.;

/// What an agent says of its account's plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanLimits {
    /// The plan's name, when the agent tells it.
    pub plan: Option<String>,
    /// The limits that reset within days: the session's or the last hours'.
    pub current: Vec<Limit>,
    pub weekly: Vec<Limit>,
    /// The credits that pay past the limits.
    pub credits: Option<String>,
    /// The times the account may still reset its limits early.
    pub resets: Vec<EarlyReset>,
}

/// A reset of the limits the account may use before they reset by themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EarlyReset {
    /// Which it is to the agent's service; `None` when only how many there are was told.
    pub id: Option<String>,
    pub title: String,
    /// When it is gone if not used.
    pub note: Option<String>,
}

/// One of the plan's limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub label: String,
    /// In percent.
    pub used: f32,
    /// When it resets, or what starts it.
    pub note: Option<String>,
    pub warn: bool,
    /// What used it, each with its share of the use in percent.
    pub shares: Vec<(String, f32)>,
}

/// What came of using an early reset, in words.
pub fn reset_outcome(outcome: LimitReset) -> &'static str {
    match outcome {
        LimitReset::Reset | LimitReset::AlreadyRedeemed => "Your limits were reset.",
        LimitReset::NothingToReset => "There is nothing to reset now. No reset was used.",
        LimitReset::NoCredit => "The account has no reset left.",
    }
}

/// Where Claude's early resets and offers are: Claude Code tells of neither.
pub const CLAUDE_USAGE_PAGE: &str = "https://claude.ai/settings/usage";

impl PlanLimits {
    /// Read the report `info` of Claude Code, Codex or Antigravity.
    pub fn read(info: &Value) -> Self {
        let mut limits = Self { plan: plan_name(info), ..Self::default() };
        limits.read_claude(info);
        limits.read_codex(info);
        limits.read_antigravity(info);
        limits
    }

    pub fn is_empty(&self) -> bool {
        self.current.is_empty() && self.weekly.is_empty() && self.credits.is_none() && self.resets.is_empty()
    }

    fn add(&mut self, weekly: bool, limit: Limit) {
        match weekly {
            true => self.weekly.push(limit),
            false => self.current.push(limit),
        }
    }

    fn read_claude(&mut self, info: &Value) {
        for limit in arr(info, "/rate_limits/limits") {
            let weekly = text(limit, "group") == Some("weekly");
            let model = limit.pointer("/scope/model/display_name").and_then(Value::as_str);
            let label = match (model, weekly) {
                (Some(model), _) => format!("{model} only"),
                (None, true) => "All models".to_owned(),
                (None, false) => "Current session".to_owned(),
            };
            let used = num(limit, "percent") as f32;
            let resets = text(limit, "resets_at").and_then(reset_time).map(resets_at);
            let note = resets.or_else(|| (!weekly && used == 0.).then(|| "Starts with your first message".to_owned()));
            let shares = match weekly && model.is_none() {
                true => shares(info),
                false => Vec::new(),
            };
            let warn = used >= WARN_FROM || text(limit, "severity").is_some_and(|severity| severity != "normal");
            self.add(weekly, Limit { label, used, note, warn, shares });
        }
        self.credits = claude_credits(info);
    }

    fn read_codex(&mut self, info: &Value) {
        let limits = info.pointer("/rateLimits/rateLimits").unwrap_or(&Value::Null);
        for window in ["primary", "secondary"].iter().filter_map(|key| limits.get(key)).filter(|window| !window.is_null()) {
            let minutes = num(window, "windowDurationMins");
            let used = num(window, "usedPercent") as f32;
            let note = window.get("resetsAt").and_then(Value::as_i64).and_then(reset_unix).map(resets_at);
            self.add(minutes >= WEEK_MINUTES, Limit { label: window_label(minutes), used, note, warn: used >= WARN_FROM, shares: Vec::new() });
        }
        if limits.is_null() {
            return;
        }
        let credits = limits.get("credits").unwrap_or(&Value::Null);
        let is = |key: &str| credits.get(key).and_then(Value::as_bool) == Some(true);
        if is("unlimited") {
            self.credits = Some("Unlimited".to_owned());
        } else if is("hasCredits") {
            self.credits = Some(text(credits, "balance").unwrap_or("0").to_owned());
        }
        self.resets = codex_resets(info);
    }

    fn read_antigravity(&mut self, info: &Value) {
        for bucket in antigravity_buckets(info) {
            let limit = Limit {
                label: bucket.label,
                used: 100. - bucket.remaining_pct,
                note: bucket.reset.map(resets_at),
                warn: bucket.warn,
                shares: Vec::new(),
            };
            self.add(bucket.weekly, limit);
        }
    }
}

fn plan_name(info: &Value) -> Option<String> {
    let name = text(info, "subscription_type").or_else(|| info.pointer("/account/account/planType").and_then(Value::as_str))?;
    let mut letters = name.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

fn resets_at(time: String) -> String {
    format!("Resets {time}")
}

/// What used Claude's week, by product.
fn shares(info: &Value) -> Vec<(String, f32)> {
    arr(info, "/rate_limits/seven_day_breakdown/rows")
        .into_iter()
        .filter_map(|row| Some((text(row, "display_name")?.to_owned(), num(row, "percent") as f32)))
        .filter(|(_, share)| *share > 0.)
        .collect()
}

/// What Claude's usage credits paid past the limits, while they are on.
fn claude_credits(info: &Value) -> Option<String> {
    let spend = info.pointer("/rate_limits/spend").filter(|spend| spend.get("enabled").and_then(Value::as_bool) == Some(true))?;
    let spent = money(spend.get("used")?)?;
    Some(match spend.get("limit").and_then(money) {
        Some(limit) => format!("{spent} of {limit} used"),
        None => format!("{spent} used"),
    })
}

/// An amount as Claude tells it, in its currency's smallest unit.
fn money(amount: &Value) -> Option<String> {
    let minor = amount.get("amount_minor")?.as_f64()?;
    let digits = amount.get("exponent").and_then(Value::as_u64).unwrap_or(2) as usize;
    let value = minor / 10_f64.powi(digits as i32);
    Some(match text(amount, "currency") {
        Some("USD") | None => format!("${value:.digits$}"),
        Some(currency) => format!("{value:.digits$} {currency}"),
    })
}

/// The early resets Codex's account has. The list may be shorter than their count, or missing.
fn codex_resets(info: &Value) -> Vec<EarlyReset> {
    let count = info.pointer("/rateLimits/rateLimitResetCredits/availableCount").and_then(Value::as_u64).unwrap_or(0) as usize;
    let unnamed = || EarlyReset { id: None, title: "Limit reset".to_owned(), note: None };
    let told = arr(info, "/rateLimits/rateLimitResetCredits/credits").into_iter().filter(|credit| text(credit, "status") == Some("available")).map(|credit| EarlyReset {
        id: text(credit, "id").map(str::to_owned),
        title: text(credit, "title").unwrap_or("Limit reset").to_owned(),
        note: credit.get("expiresAt").and_then(Value::as_i64).and_then(reset_unix).map(|time| format!("Expires {time}")),
    });
    told.chain(std::iter::repeat_with(unnamed)).take(count).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn labels(limits: &[Limit]) -> Vec<&str> {
        limits.iter().map(|limit| limit.label.as_str()).collect()
    }

    /// As Claude Code 2.1.358 answers.
    #[test]
    fn claude_s_session_and_week_are_told_apart() {
        let limits = PlanLimits::read(&json!({ "subscription_type": "max", "rate_limits": {
            "limits": [
                { "kind": "session", "group": "session", "percent": 0, "resets_at": null, "severity": "normal", "scope": null },
                { "kind": "weekly_all", "group": "weekly", "percent": 85, "resets_at": "2027-01-03T21:00:00+00:00", "severity": "normal", "scope": null },
                { "kind": "weekly_scoped", "group": "weekly", "percent": 0, "resets_at": "2027-01-03T21:00:00+00:00", "severity": "normal", "scope": { "model": { "display_name": "Fable" } } },
            ],
            "seven_day_breakdown": { "rows": [
                { "display_name": "Claude Code", "percent": 99 }, { "display_name": "Chats", "percent": 1 }, { "display_name": "Other", "percent": 0 },
            ] },
        } }));
        assert_eq!(limits.plan.as_deref(), Some("Max"));
        assert_eq!(labels(&limits.current), ["Current session"]);
        assert_eq!(limits.current[0].note.as_deref(), Some("Starts with your first message"));
        assert_eq!(labels(&limits.weekly), ["All models", "Fable only"]);
        assert!(limits.weekly[0].warn && !limits.weekly[1].warn);
        assert!(limits.weekly[0].note.as_deref().unwrap().starts_with("Resets "));
        assert_eq!(limits.weekly[0].shares, [("Claude Code".to_owned(), 99.), ("Chats".to_owned(), 1.)]);
        assert!(limits.weekly[1].shares.is_empty());
    }

    /// As Codex 0.177 answers.
    #[test]
    fn codex_s_windows_are_sorted_by_their_length() {
        let limits = PlanLimits::read(&json!({
            "account": { "account": { "planType": "plus" } },
            "rateLimits": {
                "rateLimits": {
                    "primary": { "usedPercent": 35, "windowDurationMins": 300, "resetsAt": 1799039535 },
                    "secondary": { "usedPercent": 10, "windowDurationMins": 10080, "resetsAt": 1799039535 },
                    "credits": { "hasCredits": true, "unlimited": false, "balance": "12" },
                },
                "rateLimitResetCredits": { "availableCount": 2, "credits": [
                    { "id": "c1", "status": "available", "title": "Welcome reset", "expiresAt": 1799039535, "grantedAt": 1, "resetType": "codexRateLimits" },
                    { "id": "c0", "status": "redeemed", "grantedAt": 1, "resetType": "codexRateLimits" },
                ] },
            },
        }));
        assert_eq!(limits.plan.as_deref(), Some("Plus"));
        assert_eq!((labels(&limits.current), limits.current[0].used), (vec!["5-hour limit"], 35.));
        assert_eq!(labels(&limits.weekly), ["Weekly limit"]);
        assert_eq!(limits.credits.as_deref(), Some("12"));
        let [welcome, unnamed] = limits.resets.as_slice() else {
            panic!("two resets are left: {:?}", limits.resets);
        };
        assert_eq!((welcome.id.as_deref(), welcome.title.as_str()), (Some("c1"), "Welcome reset"));
        assert!(welcome.note.as_deref().unwrap().starts_with("Expires "));
        assert_eq!((unnamed.id.as_deref(), unnamed.title.as_str()), (None, "Limit reset"));
    }

    #[test]
    fn claude_s_credits_show_while_they_are_on() {
        let spend = |enabled: bool| json!({ "rate_limits": { "spend": {
            "enabled": enabled, "used": { "amount_minor": 1250, "currency": "USD", "exponent": 2 }, "limit": null,
        } } });
        assert_eq!(PlanLimits::read(&spend(true)).credits.as_deref(), Some("$12.50 used"));
        assert_eq!(PlanLimits::read(&spend(false)).credits, None);
    }

    #[test]
    fn antigravity_tells_what_is_left() {
        let limits = PlanLimits::read(&json!({ "command": { "data": { "groups": [{ "name": "Gemini Models", "buckets": [
            { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.75 },
            { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.5 },
        ] }] } } }));
        assert_eq!((labels(&limits.current), limits.current[0].used), (vec!["Gemini · 5-hour"], 50.));
        assert_eq!((labels(&limits.weekly), limits.weekly[0].used), (vec!["Gemini · Weekly"], 25.));
    }

    #[test]
    fn an_agent_without_limits_has_none() {
        assert!(PlanLimits::read(&Value::Null).is_empty());
    }
}
