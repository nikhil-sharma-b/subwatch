use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};

use crate::{ModelQuotaWindow, Provider, QuotaSnapshot, QuotaWindow};

pub fn query() -> Result<QuotaSnapshot> {
    query_with(OsStr::new("codex"))
}

pub fn query_with(command: &OsStr) -> Result<QuotaSnapshot> {
    let mut child = Command::new(command)
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start `codex app-server`")?;
    let mut stdin = child
        .stdin
        .take()
        .context("Codex App Server has no stdin")?;
    let stdout = child
        .stdout
        .take()
        .context("Codex App Server has no stdout")?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sender.send(line).is_err() {
                break;
            }
        }
    });

    send(
        &mut stdin,
        json!({
            "method": "initialize",
            "id": 1,
            "params": {"clientInfo": {"name": "subwatch", "version": env!("CARGO_PKG_VERSION")}}
        }),
    )?;
    receive_id(&receiver, 1)?;
    send(&mut stdin, json!({"method": "initialized", "params": {}}))?;
    send(
        &mut stdin,
        json!({"method": "account/rateLimits/read", "id": 2, "params": {}}),
    )?;
    let response = receive_id(&receiver, 2);
    let _ = child.kill();
    let response = response?;
    if let Some(error) = response.get("error") {
        bail!("Codex App Server error: {error}");
    }
    let mut snapshot = parse_result(
        response
            .get("result")
            .context("Codex response has no result")?,
    )?;
    if let Some(persisted) = latest_session_snapshot() {
        prefer_higher_active_usage(
            &mut snapshot.primary,
            persisted.primary,
            snapshot.observed_at,
        );
        prefer_higher_active_usage(
            &mut snapshot.secondary,
            persisted.secondary,
            snapshot.observed_at,
        );
    }
    Ok(snapshot)
}

fn send(stdin: &mut impl Write, value: Value) -> Result<()> {
    serde_json::to_writer(&mut *stdin, &value)?;
    stdin.write_all(b"\n")?;
    stdin.flush()?;
    Ok(())
}

fn receive_id(receiver: &mpsc::Receiver<std::io::Result<String>>, id: u64) -> Result<Value> {
    loop {
        let line = receiver
            .recv_timeout(Duration::from_secs(10))
            .context("timed out waiting for Codex App Server")??;
        let value: Value = serde_json::from_str(&line).context("invalid Codex App Server JSON")?;
        if value.get("id").and_then(Value::as_u64) == Some(id) {
            return Ok(value);
        }
    }
}

pub fn parse_result(result: &Value) -> Result<QuotaSnapshot> {
    let limits = result.get("rateLimits").unwrap_or(result);
    let primary = parse_window(limits.get("primary"))?;
    let secondary = parse_window(limits.get("secondary"))?;
    let mut model_scoped = Vec::new();
    if let Some(by_limit_id) = result.get("rateLimitsByLimitId").and_then(Value::as_object) {
        for (limit_id, limits) in by_limit_id {
            if limit_id == "codex" || limits.get("limitId").and_then(Value::as_str) == Some("codex")
            {
                continue;
            }
            let window =
                parse_window(limits.get("primary"))?.or(parse_window(limits.get("secondary"))?);
            if let Some(window) = window {
                let model = limits
                    .get("limitName")
                    .and_then(Value::as_str)
                    .unwrap_or(limit_id)
                    .to_owned();
                model_scoped.push(ModelQuotaWindow { model, window });
            }
        }
    }
    if primary.is_none() && secondary.is_none() && model_scoped.is_empty() {
        bail!("Codex response contains no quota windows");
    }
    Ok(QuotaSnapshot {
        provider: Provider::Codex,
        observed_at: Utc::now(),
        primary,
        secondary,
        model_scoped,
    })
}

fn parse_window(value: Option<&Value>) -> Result<Option<QuotaWindow>> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let used_percent = value
        .get("usedPercent")
        .and_then(Value::as_f64)
        .with_context(|| format!("Codex quota window has no numeric usedPercent: {value}"))?;
    let duration_minutes = value.get("windowDurationMins").and_then(Value::as_u64);
    let resets_at = match value.get("resetsAt").and_then(Value::as_i64) {
        Some(timestamp) => Some(
            Utc.timestamp_opt(timestamp, 0)
                .single()
                .context("invalid Codex reset timestamp")?,
        ),
        None => None,
    };
    Ok(Some(QuotaWindow {
        used_percent,
        duration_minutes,
        resets_at,
    }))
}

fn latest_session_snapshot() -> Option<QuotaSnapshot> {
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))?;
    let latest = latest_jsonl(&codex_home.join("sessions"))?;
    let file = fs::File::open(latest).ok()?;
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| parse_session_line(&line))
        .last()
}

fn latest_jsonl(directory: &Path) -> Option<PathBuf> {
    let mut latest = None;
    let mut directories = vec![directory.to_owned()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).ok()?.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                directories.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            {
                let modified = entry.metadata().ok()?.modified().ok()?;
                if latest
                    .as_ref()
                    .is_none_or(|(_, latest_modified)| modified > *latest_modified)
                {
                    latest = Some((path, modified));
                }
            }
        }
    }
    latest.map(|(path, _)| path)
}

fn parse_session_line(line: &str) -> Option<QuotaSnapshot> {
    let value: Value = serde_json::from_str(line).ok()?;
    let rate_limits = value.pointer("/payload/rate_limits")?;
    if rate_limits.get("limit_id").and_then(Value::as_str) != Some("codex") {
        return None;
    }
    let observed_at = value
        .get("timestamp")
        .and_then(Value::as_str)?
        .parse()
        .ok()?;
    Some(QuotaSnapshot {
        provider: Provider::Codex,
        observed_at,
        primary: parse_session_window(rate_limits.get("primary")),
        secondary: parse_session_window(rate_limits.get("secondary")),
        model_scoped: Vec::new(),
    })
}

fn parse_session_window(value: Option<&Value>) -> Option<QuotaWindow> {
    let value = value?;
    Some(QuotaWindow {
        used_percent: value.get("used_percent")?.as_f64()?,
        duration_minutes: value.get("window_minutes").and_then(Value::as_u64),
        resets_at: value
            .get("resets_at")
            .and_then(Value::as_i64)
            .and_then(|timestamp| Utc.timestamp_opt(timestamp, 0).single()),
    })
}

fn prefer_higher_active_usage(
    current: &mut Option<QuotaWindow>,
    persisted: Option<QuotaWindow>,
    observed_at: chrono::DateTime<Utc>,
) {
    let (Some(current), Some(persisted)) = (current.as_mut(), persisted) else {
        return;
    };
    let Some(reset) = persisted.resets_at else {
        return;
    };
    if reset > observed_at
        && current.duration_minutes == persisted.duration_minutes
        && current.resets_at == persisted.resets_at
        && persisted.used_percent > current.used_percent
    {
        *current = persisted;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rate_limit_result() {
        let snapshot = parse_result(&json!({"rateLimits": {"primary": {"usedPercent": 25.0, "windowDurationMins": 300, "resetsAt": 1783790000}, "secondary": {"usedPercent": 10.0, "windowDurationMins": 10080, "resetsAt": 1784300000}}})).unwrap();
        assert_eq!(snapshot.headline_percent(), Some(25));
    }

    #[test]
    fn parses_model_scoped_rate_limits() {
        let snapshot = parse_result(&json!({
            "rateLimits": {
                "limitId": "codex",
                "primary": {
                    "usedPercent": 13,
                    "windowDurationMins": 10080,
                    "resetsAt": 1786210200
                },
                "secondary": null
            },
            "rateLimitsByLimitId": {
                "codex": {
                    "limitId": "codex",
                    "limitName": null,
                    "primary": {
                        "usedPercent": 13,
                        "windowDurationMins": 10080,
                        "resetsAt": 1786210200
                    }
                },
                "codex_spark": {
                    "limitId": "codex_spark",
                    "limitName": "GPT-5.3-Codex-Spark",
                    "primary": {
                        "usedPercent": 0,
                        "windowDurationMins": 10080,
                        "resetsAt": 1786469220
                    }
                }
            }
        }))
        .unwrap();

        assert_eq!(snapshot.headline_percent(), Some(13));
        assert_eq!(snapshot.model_scoped.len(), 1);
        assert_eq!(snapshot.model_scoped[0].model, "GPT-5.3-Codex-Spark");
        assert_eq!(snapshot.model_scoped[0].window.used_percent, 0.0);
    }

    #[test]
    fn session_usage_floor_requires_same_window() {
        let observed_at = Utc.timestamp_opt(1785840000, 0).unwrap();
        let mut current = Some(QuotaWindow {
            used_percent: 13.0,
            duration_minutes: Some(10_080),
            resets_at: Utc.timestamp_opt(1786210200, 0).single(),
        });
        let persisted = Some(QuotaWindow {
            used_percent: 35.0,
            duration_minutes: Some(10_080),
            resets_at: Utc.timestamp_opt(1785949920, 0).single(),
        });

        prefer_higher_active_usage(&mut current, persisted, observed_at);

        assert_eq!(current.unwrap().used_percent, 13.0);
    }

    #[test]
    fn ignores_null_rate_limit_window() {
        let snapshot = parse_result(&json!({
            "rateLimits": {
                "primary": null,
                "secondary": {
                    "usedPercent": 10,
                    "windowDurationMins": 10080,
                    "resetsAt": 1784300000
                }
            }
        }))
        .unwrap();
        assert!(snapshot.primary.is_none());
        assert_eq!(snapshot.secondary.unwrap().used_percent, 10.0);
    }

    #[test]
    fn parses_persisted_session_rate_limits() {
        let snapshot = parse_session_line(r#"{"timestamp":"2026-07-11T05:20:21.437Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":50.0,"window_minutes":300,"resets_at":1783788581},"secondary":{"used_percent":14.0,"window_minutes":10080,"resets_at":1784355092}}}}"#).unwrap();
        assert_eq!(snapshot.primary.unwrap().used_percent, 50.0);
        assert_eq!(snapshot.secondary.unwrap().used_percent, 14.0);
    }
}
