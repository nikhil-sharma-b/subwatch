use anyhow::{Context, Result, bail};
use chrono::{TimeZone, Utc};
use serde_json::Value;

use crate::{Provider, QuotaSnapshot, QuotaWindow};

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
    })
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
}
