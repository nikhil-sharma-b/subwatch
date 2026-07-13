use std::io::{self, Read};
use std::process::Command;
use std::thread;
use std::time::Duration as StdDuration;

use anyhow::Result;
use chrono::Utc;
use clap::{Parser, Subcommand};
use serde_json::json;
use subwatch::presentation::{format_snapshot, status_class_at, status_title_at, tooltip};
use subwatch::{Cache, State, claude, codex, refresh};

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
    if refresh_codex {
        refresh::refresh(cache).state
    } else {
        cache.load().unwrap_or_default()
    }
}

fn waybar(state: &State) -> serde_json::Value {
    let now = Utc::now();
    json!({
        "text": status_title_at(state, now),
        "tooltip": tooltip(state),
        "class": status_class_at(state, now),
    })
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
    use subwatch::{Provider, QuotaSnapshot, QuotaWindow};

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
