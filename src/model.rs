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
    pub fn set(&mut self, snapshot: QuotaSnapshot) {
        match snapshot.provider {
            Provider::Claude => self.claude = Some(snapshot),
            Provider::Codex => self.codex = Some(snapshot),
        }
    }
}
