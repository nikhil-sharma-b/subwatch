use std::io::{self, Read};
use std::process::Command;
use std::thread;
use std::time::Duration as StdDuration;

use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use clap::{Parser, Subcommand};
use serde_json::json;
use subwatch::{Cache, QuotaSnapshot, State, claude, codex};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show current cached usage, refreshing Codex when possible.
    Status {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        no_refresh: bool,
    },
    /// Read Claude Code status-line JSON from stdin.
    ClaudeIngest,
    /// Emit persistent Waybar JSON updates.
    Waybar {
        #[arg(long, default_value_t = 300)]
        interval: u64,
    },
    /// Check dependencies, cache, and provider availability.
    Doctor,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cache = Cache::discover()?;
    match cli.command {
        Commands::Status { json, no_refresh } => {
            let state = load_state(&cache, !no_refresh);
            if json {
                println!("{}", serde_json::to_string_pretty(&state)?);
            } else {
                print_human(&state);
            }
        }
        Commands::ClaudeIngest => {
            let mut input = String::new();
            io::stdin().read_to_string(&mut input)?;
            cache.update(claude::parse(&input)?)?;
        }
        Commands::Waybar { interval } => loop {
            let state = load_state(&cache, true);
            println!("{}", serde_json::to_string(&waybar(&state))?);
            thread::sleep(StdDuration::from_secs(interval.max(30)));
        },
        Commands::Doctor => doctor(&cache),
    }
    Ok(())
}

fn load_state(cache: &Cache, refresh_codex: bool) -> State {
    if refresh_codex && let Ok(snapshot) = claude::query() {
        let _ = cache.update(snapshot);
    }
    if refresh_codex && let Ok(snapshot) = codex::query() {
        let _ = cache.update(snapshot);
    }
    cache.load().unwrap_or_default()
}

fn waybar(state: &State) -> serde_json::Value {
    let now = Utc::now();
    let snapshots = [state.claude.as_ref(), state.codex.as_ref()];
    let text = snapshots
        .iter()
        .flatten()
        .filter_map(|snapshot| {
            snapshot
                .headline_percent()
                .map(|used| format!("{} {used}%", snapshot.provider.short()))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let stale = snapshots
        .iter()
        .flatten()
        .any(|snapshot| snapshot.is_stale_at(now));
    let max_used = snapshots
        .iter()
        .flatten()
        .filter_map(|snapshot| snapshot.headline_percent())
        .max()
        .unwrap_or(0);
    let class = if stale || text.is_empty() {
        "stale"
    } else if max_used >= 90 {
        "critical"
    } else if max_used >= 75 {
        "warning"
    } else {
        "normal"
    };
    json!({"text": if text.is_empty() { "AI ?" } else { &text }, "tooltip": tooltip(state), "class": class})
}

fn tooltip(state: &State) -> String {
    [
        ("Claude", state.claude.as_ref()),
        ("Codex", state.codex.as_ref()),
    ]
    .iter()
    .map(|(provider, snapshot)| match snapshot {
        Some(snapshot) => format_snapshot(snapshot),
        None => format!("{provider}: unavailable"),
    })
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn format_snapshot(snapshot: &QuotaSnapshot) -> String {
    let stale = if snapshot.is_stale_at(Utc::now()) {
        " (stale)"
    } else {
        ""
    };
    let mut lines = vec![format!("{}{}", snapshot.provider.label(), stale)];
    for window in [&snapshot.primary, &snapshot.secondary]
        .into_iter()
        .flatten()
    {
        let duration = match window.duration_minutes {
            Some(300) => "5-hour".to_owned(),
            Some(10_080) => "7-day".to_owned(),
            Some(minutes) => format!("{minutes}-minute"),
            None => "Quota".to_owned(),
        };
        let reset = window
            .resets_at
            .map(local_time)
            .unwrap_or_else(|| "unknown".to_owned());
        lines.push(format!(
            "{duration}: {:.0}% used, resets {reset}",
            window.used_percent
        ));
    }
    for scoped in &snapshot.model_scoped {
        let reset = scoped
            .window
            .resets_at
            .map(local_time)
            .unwrap_or_else(|| "unknown".to_owned());
        lines.push(format!(
            "7-day ({}): {:.0}% used, resets {reset}",
            scoped.model, scoped.window.used_percent
        ));
    }
    lines.push(format!("Updated {}", local_time(snapshot.observed_at)));
    lines.join("\n")
}

fn local_time(value: DateTime<Utc>) -> String {
    value
        .with_timezone(&Local)
        .format("%-d %B, %Y %H:%M")
        .to_string()
}

fn print_human(state: &State) {
    for (provider, snapshot) in [("Claude", &state.claude), ("Codex", &state.codex)] {
        match snapshot {
            Some(snapshot) => println!("{}\n", format_snapshot(snapshot)),
            None => println!("{provider}: unavailable\n"),
        }
    }
}

fn doctor(cache: &Cache) {
    println!("cache: {}", cache.path().display());
    println!("cache readable: {}", cache.load().is_ok());
    for command in ["claude", "codex"] {
        let version = Command::new(command).arg("--version").output();
        match version {
            Ok(output) if output.status.success() => println!(
                "{command}: {}",
                String::from_utf8_lossy(&output.stdout).trim()
            ),
            _ => println!("{command}: unavailable"),
        }
    }
    match codex::query() {
        Ok(_) => println!("Codex quota: available"),
        Err(error) => println!("Codex quota: unavailable ({error})"),
    }
    let claude = cache.load().ok().and_then(|state| state.claude);
    println!(
        "Claude quota cache: {}",
        if claude.is_some() {
            "available"
        } else {
            "empty"
        }
    );
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use subwatch::{Provider, QuotaWindow};

    use super::*;

    #[test]
    fn stale_state_gets_stale_waybar_class() {
        let mut state = State::default();
        state.set(QuotaSnapshot {
            provider: Provider::Claude,
            observed_at: Utc::now() - Duration::hours(25),
            primary: Some(QuotaWindow {
                used_percent: 20.0,
                duration_minutes: Some(300),
                resets_at: None,
            }),
            secondary: None,
            model_scoped: Vec::new(),
        });
        assert_eq!(waybar(&state)["class"], "stale");
        assert_eq!(waybar(&state)["text"], "C 20%");
    }
}
