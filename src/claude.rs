use std::ffi::OsStr;
use std::process::Command;

use anyhow::{Context, Result, bail};
use chrono::{Datelike, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use regex::Regex;
use serde_json::Value;

use crate::{ModelQuotaWindow, Provider, QuotaSnapshot, QuotaWindow};

pub fn parse(input: &str) -> Result<QuotaSnapshot> {
    let value: Value = serde_json::from_str(input).context("invalid Claude status JSON")?;
    let limits = value
        .get("rate_limits")
        .context("Claude status has no rate_limits; run a subscription-backed prompt first")?;
    let primary = parse_window(limits.get("five_hour"), Some(300))?;
    let secondary = parse_window(limits.get("seven_day"), Some(10_080))?;
    if primary.is_none() && secondary.is_none() {
        bail!("Claude status contains no quota windows");
    }
    Ok(QuotaSnapshot {
        provider: Provider::Claude,
        observed_at: Utc::now(),
        primary,
        secondary,
        model_scoped: Vec::new(),
    })
}

pub fn query() -> Result<QuotaSnapshot> {
    query_with(OsStr::new("claude"))
}

pub fn query_with(command: &OsStr) -> Result<QuotaSnapshot> {
    let output = Command::new(command)
        // Polled every few minutes, so don't leave a saved session behind each time.
        .args([
            "-p",
            "/usage",
            "--output-format",
            "json",
            "--no-session-persistence",
        ])
        .output()
        .context("cannot run `claude -p /usage`")?;
    if !output.status.success() {
        bail!("Claude usage command failed");
    }
    let response: Value =
        serde_json::from_slice(&output.stdout).context("invalid Claude usage JSON")?;
    parse_usage(
        response
            .get("result")
            .and_then(Value::as_str)
            .context("Claude usage response has no result")?,
    )
}

pub fn parse_usage(result: &str) -> Result<QuotaSnapshot> {
    let line_pattern = Regex::new(
        r"^Current (session|week \(all models\)|week \(([^)]+)\)): ([0-9.]+)% used(?:.*? resets (.+))?$",
    )?;
    let mut primary = None;
    let mut secondary = None;
    let mut model_scoped = Vec::new();

    for line in result.lines() {
        let Some(captures) = line_pattern.captures(line) else {
            continue;
        };
        let used_percent = captures[3].parse::<f64>()?;
        let resets_at = captures
            .get(4)
            .and_then(|value| parse_reset(value.as_str()));
        let window = QuotaWindow {
            used_percent,
            duration_minutes: None,
            resets_at,
        };
        match &captures[1] {
            "session" => {
                primary = Some(QuotaWindow {
                    duration_minutes: Some(300),
                    ..window
                });
            }
            "week (all models)" => {
                secondary = Some(QuotaWindow {
                    duration_minutes: Some(10_080),
                    ..window
                });
            }
            _ => model_scoped.push(ModelQuotaWindow {
                model: captures.get(2).unwrap().as_str().to_owned(),
                window: QuotaWindow {
                    duration_minutes: Some(10_080),
                    ..window
                },
            }),
        }
    }
    if primary.is_none() && secondary.is_none() && model_scoped.is_empty() {
        bail!("Claude usage response contains no quota windows");
    }
    Ok(QuotaSnapshot {
        provider: Provider::Claude,
        observed_at: Utc::now(),
        primary,
        secondary,
        model_scoped,
    })
}

fn parse_reset(value: &str) -> Option<chrono::DateTime<Utc>> {
    let (date_time, zone) = value.rsplit_once(" (")?;
    let zone = zone.strip_suffix(')')?.parse::<Tz>().ok()?;
    let year = Utc::now().year();
    let value = format!("{date_time} {year}");
    let parsed = ["%b %d, %I:%M%P %Y", "%b %d at %I:%M%P %Y"]
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(&value, format).ok())?;
    let mut zoned = zone.from_local_datetime(&parsed).single()?;
    if zoned.with_timezone(&Utc) < Utc::now() - chrono::Duration::days(2) {
        zoned = zone
            .from_local_datetime(&parsed.with_year(year + 1)?)
            .single()?;
    }
    Some(zoned.with_timezone(&Utc))
}

fn parse_window(
    value: Option<&Value>,
    duration_minutes: Option<u64>,
) -> Result<Option<QuotaWindow>> {
    let Some(value) = value else { return Ok(None) };
    let used_percent = value
        .get("used_percentage")
        .and_then(Value::as_f64)
        .context("quota window has no numeric used_percentage")?;
    let resets_at = match value.get("resets_at").and_then(Value::as_i64) {
        Some(timestamp) => Some(
            Utc.timestamp_opt(timestamp, 0)
                .single()
                .context("invalid quota reset timestamp")?,
        ),
        None => None,
    };
    Ok(Some(QuotaWindow {
        used_percent,
        duration_minutes,
        resets_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_line_limits() {
        let snapshot = parse(r#"{"rate_limits":{"five_hour":{"used_percentage":42.4,"resets_at":1783790000},"seven_day":{"used_percentage":17,"resets_at":1784300000}}}"#).unwrap();
        assert_eq!(snapshot.headline_percent(), Some(42));
        assert_eq!(snapshot.secondary.unwrap().duration_minutes, Some(10_080));
    }

    #[test]
    fn parses_model_scoped_usage() {
        let snapshot = parse_usage("Current session: 6% used · resets Jul 11, 11:20pm (Asia/Kolkata)\nCurrent week (all models): 9% used · resets Jul 18, 5:30pm (Asia/Kolkata)\nCurrent week (Fable): 12% used · resets Jul 18, 5:30pm (Asia/Kolkata)").unwrap();
        assert_eq!(snapshot.model_scoped[0].model, "Fable");
        assert_eq!(snapshot.model_scoped[0].window.used_percent, 12.0);
        assert!(snapshot.model_scoped[0].window.resets_at.is_some());
    }

    #[test]
    fn parses_reset_with_at_separator() {
        let snapshot =
            parse_usage("Current session: 7% used · resets Jul 13 at 5:29pm (Asia/Calcutta)")
                .unwrap();
        assert!(snapshot.primary.unwrap().resets_at.is_some());
    }

    #[test]
    fn parses_reset_after_elapsed_window() {
        let snapshot = parse_usage(
            "Current session: 0% used · 6m of 5h · resets Dec 15 at 3:30pm (Asia/Calcutta)",
        )
        .unwrap();
        let primary = snapshot.primary.unwrap();
        assert_eq!(primary.used_percent, 0.0);
        assert!(primary.resets_at.is_some());
    }
}
