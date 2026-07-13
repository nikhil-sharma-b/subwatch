use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};

use crate::{Provider, QuotaSnapshot, QuotaWindow};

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
    parse_result(
        response
            .get("result")
            .context("Codex response has no result")?,
    )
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
    if primary.is_none() && secondary.is_none() {
        bail!("Codex response contains no quota windows");
    }
    Ok(QuotaSnapshot {
        provider: Provider::Codex,
        observed_at: Utc::now(),
        primary,
        secondary,
        model_scoped: Vec::new(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rate_limit_result() {
        let snapshot = parse_result(&json!({"rateLimits": {"primary": {"usedPercent": 25.0, "windowDurationMins": 300, "resetsAt": 1783790000}, "secondary": {"usedPercent": 10.0, "windowDurationMins": 10080, "resetsAt": 1784300000}}})).unwrap();
        assert_eq!(snapshot.headline_percent(), Some(25));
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
}
