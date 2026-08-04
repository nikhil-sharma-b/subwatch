use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

pub const STALE_AFTER: Duration = Duration::hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Claude => "C",
            Self::Codex => "X",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub used_percent: f64,
    pub duration_minutes: Option<u64>,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub provider: Provider,
    pub observed_at: DateTime<Utc>,
    pub primary: Option<QuotaWindow>,
    pub secondary: Option<QuotaWindow>,
    #[serde(default)]
    pub model_scoped: Vec<ModelQuotaWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelQuotaWindow {
    pub model: String,
    pub window: QuotaWindow,
}

impl QuotaSnapshot {
    pub fn is_stale_at(&self, now: DateTime<Utc>) -> bool {
        now.signed_duration_since(self.observed_at) > STALE_AFTER
    }

    pub fn headline_percent(&self) -> Option<u8> {
        self.primary
            .as_ref()
            .map(|window| window.used_percent.clamp(0.0, 100.0).round() as u8)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub claude: Option<QuotaSnapshot>,
    pub codex: Option<QuotaSnapshot>,
}

impl State {
    pub fn set(&mut self, mut snapshot: QuotaSnapshot) {
        match snapshot.provider {
            Provider::Claude => self.claude = Some(snapshot),
            Provider::Codex => {
                if let Some(previous) = &self.codex {
                    preserve_unreset_usage(
                        &mut snapshot.primary,
                        &previous.primary,
                        snapshot.observed_at,
                    );
                    preserve_unreset_usage(
                        &mut snapshot.secondary,
                        &previous.secondary,
                        snapshot.observed_at,
                    );
                }
                self.codex = Some(snapshot);
            }
        }
    }
}

fn preserve_unreset_usage(
    current: &mut Option<QuotaWindow>,
    previous: &Option<QuotaWindow>,
    observed_at: DateTime<Utc>,
) {
    let (Some(current), Some(previous), Some(previous_reset)) = (
        current.as_mut(),
        previous.as_ref(),
        previous.as_ref().and_then(|window| window.resets_at),
    ) else {
        return;
    };
    if previous_reset > observed_at
        && current.duration_minutes == previous.duration_minutes
        && current.resets_at == previous.resets_at
        && current.used_percent < previous.used_percent
    {
        *current = previous.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codex_snapshot(
        observed_at: DateTime<Utc>,
        used_percent: f64,
        resets_at: DateTime<Utc>,
    ) -> QuotaSnapshot {
        QuotaSnapshot {
            provider: Provider::Codex,
            observed_at,
            primary: Some(QuotaWindow {
                used_percent,
                duration_minutes: Some(300),
                resets_at: Some(resets_at),
            }),
            secondary: None,
            model_scoped: Vec::new(),
        }
    }

    #[test]
    fn ignores_codex_usage_regression_before_reset() {
        let now = Utc::now();
        let reset = now + Duration::hours(2);
        let mut state = State::default();
        state.set(codex_snapshot(now, 50.0, reset));
        state.set(codex_snapshot(now + Duration::minutes(1), 6.0, reset));

        assert_eq!(state.codex.unwrap().primary.unwrap().used_percent, 50.0);
    }

    #[test]
    fn accepts_codex_usage_drop_for_different_reset_window() {
        let now = Utc::now();
        let mut state = State::default();
        state.set(codex_snapshot(now, 35.0, now + Duration::hours(12)));
        state.set(codex_snapshot(
            now + Duration::minutes(1),
            13.0,
            now + Duration::days(4),
        ));

        let current = state.codex.unwrap().primary.unwrap();
        assert_eq!(current.used_percent, 13.0);
        assert_eq!(current.resets_at, Some(now + Duration::days(4)));
    }

    #[test]
    fn accepts_codex_usage_drop_after_reset() {
        let now = Utc::now();
        let mut state = State::default();
        state.set(codex_snapshot(now, 50.0, now + Duration::hours(2)));
        state.set(codex_snapshot(
            now + Duration::hours(3),
            6.0,
            now + Duration::hours(8),
        ));

        assert_eq!(state.codex.unwrap().primary.unwrap().used_percent, 6.0);
    }
}
