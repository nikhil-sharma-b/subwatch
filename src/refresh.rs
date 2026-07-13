use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::{Cache, State, claude, codex};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderErrors {
    pub claude: Option<String>,
    pub codex: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RefreshResult {
    pub state: State,
    pub errors: ProviderErrors,
}

pub fn refresh(cache: &Cache) -> RefreshResult {
    refresh_with_commands(cache, OsStr::new("claude"), OsStr::new("codex"))
}

pub fn refresh_with_commands(
    cache: &Cache,
    claude_command: &OsStr,
    codex_command: &OsStr,
) -> RefreshResult {
    let mut errors = ProviderErrors::default();

    match claude::query_with(claude_command) {
        Ok(snapshot) => {
            if let Err(error) = cache.update(snapshot) {
                errors.claude = Some(error.to_string());
            }
        }
        Err(error) => errors.claude = Some(error.to_string()),
    }
    match codex::query_with(codex_command) {
        Ok(snapshot) => {
            if let Err(error) = cache.update(snapshot) {
                errors.codex = Some(error.to_string());
            }
        }
        Err(error) => errors.codex = Some(error.to_string()),
    }

    let state = cache.load().unwrap_or_else(|error| {
        let message = error.to_string();
        errors.claude.get_or_insert_with(|| message.clone());
        errors.codex.get_or_insert(message);
        State::default()
    });
    RefreshResult { state, errors }
}

pub fn resolve_command(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 && is_executable(candidate) {
        return Some(candidate.to_owned());
    }

    let mut directories = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    directories.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    if let Some(home) = dirs::home_dir() {
        directories.extend([
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            home.join(".npm-global/bin"),
        ]);
    }

    directories
        .into_iter()
        .map(|directory| directory.join(name))
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use tempfile::tempdir;

    use super::*;
    use crate::{Provider, QuotaSnapshot};

    #[test]
    fn failures_preserve_cached_state() {
        let dir = tempdir().unwrap();
        let cache = Cache::at(dir.path().join("state.json"));
        cache
            .update(QuotaSnapshot {
                provider: Provider::Claude,
                observed_at: Utc::now(),
                primary: None,
                secondary: None,
                model_scoped: Vec::new(),
            })
            .unwrap();

        let missing = OsStr::new("subwatch-command-that-does-not-exist");
        let result = refresh_with_commands(&cache, missing, missing);

        assert!(result.state.claude.is_some());
        assert!(result.errors.claude.is_some());
        assert!(result.errors.codex.is_some());
    }
}
