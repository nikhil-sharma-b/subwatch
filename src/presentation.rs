use chrono::{DateTime, Local, Utc};

use crate::{QuotaSnapshot, State};

pub fn status_title(state: &State) -> String {
    status_title_at(state, Utc::now())
}

pub fn status_title_at(state: &State, _now: DateTime<Utc>) -> String {
    let text = snapshots(state)
        .flatten()
        .filter_map(|snapshot| {
            snapshot
                .headline_percent()
                .map(|used| format!("{} {used}%", snapshot.provider.short()))
        })
        .collect::<Vec<_>>()
        .join(" · ");

    if text.is_empty() {
        "AI ?".to_owned()
    } else {
        text
    }
}

pub fn status_class_at(state: &State, now: DateTime<Utc>) -> &'static str {
    let stale = snapshots(state)
        .flatten()
        .any(|snapshot| snapshot.is_stale_at(now));
    let max_used = snapshots(state)
        .flatten()
        .filter_map(|snapshot| snapshot.headline_percent())
        .max()
        .unwrap_or(0);

    if stale || status_title_at(state, now) == "AI ?" {
        "stale"
    } else if max_used >= 90 {
        "critical"
    } else if max_used >= 75 {
        "warning"
    } else {
        "normal"
    }
}

pub fn tooltip(state: &State) -> String {
    tooltip_at(state, Utc::now())
}

pub fn tooltip_at(state: &State, now: DateTime<Utc>) -> String {
    [
        ("Claude", state.claude.as_ref()),
        ("Codex", state.codex.as_ref()),
    ]
    .iter()
    .map(|(provider, snapshot)| match snapshot {
        Some(snapshot) => format_snapshot_at(snapshot, now),
        None => format!("{provider}: unavailable"),
    })
    .collect::<Vec<_>>()
    .join("\n\n")
}

pub fn format_snapshot(snapshot: &QuotaSnapshot) -> String {
    format_snapshot_at(snapshot, Utc::now())
}

pub fn format_snapshot_at(snapshot: &QuotaSnapshot, now: DateTime<Utc>) -> String {
    snapshot_lines_at(snapshot, now).join("\n")
}

pub fn snapshot_lines_at(snapshot: &QuotaSnapshot, now: DateTime<Utc>) -> Vec<String> {
    let stale = if snapshot.is_stale_at(now) {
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
    lines
}

pub fn local_time(value: DateTime<Utc>) -> String {
    value
        .with_timezone(&Local)
        .format("%-d %B, %Y %H:%M")
        .to_string()
}

fn snapshots(state: &State) -> impl Iterator<Item = Option<&QuotaSnapshot>> {
    [state.claude.as_ref(), state.codex.as_ref()].into_iter()
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;
    use crate::{Provider, QuotaWindow};

    fn snapshot(
        provider: Provider,
        used_percent: f64,
        observed_at: DateTime<Utc>,
    ) -> QuotaSnapshot {
        QuotaSnapshot {
            provider,
            observed_at,
            primary: Some(QuotaWindow {
                used_percent,
                duration_minutes: Some(300),
                resets_at: None,
            }),
            secondary: None,
            model_scoped: Vec::new(),
        }
    }

    #[test]
    fn builds_dual_provider_title() {
        let now = Utc::now();
        let mut state = State::default();
        state.set(snapshot(Provider::Claude, 42.4, now));
        state.set(snapshot(Provider::Codex, 24.6, now));
        assert_eq!(status_title_at(&state, now), "C 42% · X 25%");
    }

    #[test]
    fn empty_state_is_stale_and_unknown() {
        let now = Utc::now();
        let state = State::default();
        assert_eq!(status_title_at(&state, now), "AI ?");
        assert_eq!(status_class_at(&state, now), "stale");
    }

    #[test]
    fn class_uses_thresholds_and_staleness() {
        let now = Utc::now();
        let mut state = State::default();
        state.set(snapshot(Provider::Claude, 75.0, now));
        assert_eq!(status_class_at(&state, now), "warning");
        state.set(snapshot(Provider::Codex, 90.0, now));
        assert_eq!(status_class_at(&state, now), "critical");
        state.set(snapshot(Provider::Claude, 20.0, now - Duration::hours(25)));
        assert_eq!(status_class_at(&state, now), "stale");
    }

    #[test]
    fn snapshot_lines_include_all_windows() {
        let now = Utc::now();
        let snapshot = snapshot(Provider::Claude, 42.0, now);
        let lines = snapshot_lines_at(&snapshot, now);
        assert_eq!(lines[0], "Claude");
        assert!(lines[1].starts_with("5-hour: 42% used"));
        assert!(lines[2].starts_with("Updated "));
    }
}
