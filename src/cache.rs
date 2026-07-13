use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use fs2::FileExt;

use crate::{QuotaSnapshot, State};

#[derive(Debug, Clone)]
pub struct Cache {
    path: PathBuf,
}

impl Cache {
    pub fn discover() -> Result<Self> {
        let base = dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .context("cannot determine user state directory")?;
        Ok(Self::at(base.join("subwatch").join("state.json")))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<State> {
        let lock = self.lock_file()?;
        FileExt::lock_shared(&lock)?;
        self.load_unlocked()
    }

    fn load_unlocked(&self) -> Result<State> {
        if !self.path.exists() {
            return Ok(State::default());
        }
        let data =
            fs::read(&self.path).with_context(|| format!("cannot read {}", self.path.display()))?;
        serde_json::from_slice(&data)
            .with_context(|| format!("invalid cache {}", self.path.display()))
    }

    pub fn update(&self, snapshot: QuotaSnapshot) -> Result<State> {
        let lock = self.lock_file()?;
        lock.lock_exclusive()?;
        let mut state = self.load_unlocked()?;
        state.set(snapshot);
        self.store_unlocked(&state)?;
        Ok(state)
    }

    pub fn store(&self, state: &State) -> Result<()> {
        let lock = self.lock_file()?;
        lock.lock_exclusive()?;
        self.store_unlocked(state)
    }

    fn store_unlocked(&self, state: &State) -> Result<()> {
        let parent = self.path.parent().context("cache path has no parent")?;
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
        let temporary = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(state)?;

        let mut options = OpenOptions::new();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .with_context(|| format!("cannot write {}", temporary.display()))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &self.path)?;
        Ok(())
    }

    fn lock_file(&self) -> Result<File> {
        let parent = self.path.parent().context("cache path has no parent")?;
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
        let path = self.path.with_extension("json.lock");
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::thread;

    use chrono::Utc;
    use tempfile::tempdir;

    use super::*;
    use crate::Provider;

    #[test]
    fn round_trips_state() {
        let dir = tempdir().unwrap();
        let cache = Cache::at(dir.path().join("nested/state.json"));
        cache
            .update(QuotaSnapshot {
                provider: Provider::Claude,
                observed_at: Utc::now(),
                primary: None,
                secondary: None,
                model_scoped: Vec::new(),
            })
            .unwrap();
        assert!(cache.load().unwrap().claude.is_some());
    }

    #[test]
    fn concurrent_provider_updates_are_merged() {
        let dir = tempdir().unwrap();
        let cache = Cache::at(dir.path().join("nested/state.json"));
        let barrier = Arc::new(Barrier::new(2));
        let threads = [Provider::Claude, Provider::Codex].map(|provider| {
            let cache = cache.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                cache
                    .update(QuotaSnapshot {
                        provider,
                        observed_at: Utc::now(),
                        primary: None,
                        secondary: None,
                        model_scoped: Vec::new(),
                    })
                    .unwrap();
            })
        });
        for thread in threads {
            thread.join().unwrap();
        }

        let state = cache.load().unwrap();
        assert!(state.claude.is_some());
        assert!(state.codex.is_some());
    }
}
