use std::path::{Path, PathBuf};

use anlg_storage::global::compute_default_base_in;

use crate::channel::{NIGHTLY_IDENTIFIER, STABLE_IDENTIFIER};

pub const DB_FILENAME: &str = "app.db";
pub const DB_RESET_MARKER: &str = "app.db.reset-requested";
pub const STORE_FILENAME: &str = "store.json";
pub const LAUNCH_LOCK_FILENAME: &str = "launch.lock";

pub fn channel_lock_filename(identifier: &str) -> String {
    format!("{identifier}.running.lock")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locations {
    pub identifier: String,
    pub base: PathBuf,
    pub database_dir: PathBuf,
    pub local_data_dir: PathBuf,
}

impl Locations {
    pub fn resolve(identifier: &str) -> Option<Self> {
        Some(Self::resolve_in(
            &dirs::data_dir()?,
            &dirs::data_local_dir()?,
            identifier,
        ))
    }

    pub fn resolve_in(
        data_dir: &Path,
        data_local_dir: &Path,
        identifier: &str,
    ) -> Self {
        Self {
            identifier: identifier.to_string(),
            base: compute_default_base_in(data_dir, identifier),
            database_dir: desktop_db_dir_in(data_dir, identifier),
            local_data_dir: data_local_dir.join(identifier),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.database_dir.join(DB_FILENAME)
    }

    pub fn app_data_dir(&self) -> Option<PathBuf> {
        app_data_dir(&self.identifier)
    }

    pub fn app_cache_dir(&self) -> Option<PathBuf> {
        app_cache_dir(&self.identifier)
    }
}

pub fn app_data_dir(identifier: &str) -> Option<PathBuf> {
    Some(app_data_dir_in(&dirs::data_dir()?, identifier))
}

pub fn app_data_dir_in(data_dir: &Path, identifier: &str) -> PathBuf {
    data_dir.join(identifier)
}

pub fn app_cache_dir(identifier: &str) -> Option<PathBuf> {
    Some(app_cache_dir_in(&dirs::cache_dir()?, identifier))
}

pub fn app_cache_dir_in(cache_dir: &Path, identifier: &str) -> PathBuf {
    cache_dir.join(identifier)
}

pub fn database_identifier(identifier: &str) -> &str {
    if identifier == NIGHTLY_IDENTIFIER {
        STABLE_IDENTIFIER
    } else {
        identifier
    }
}

fn desktop_db_dir_in(data_dir: &Path, identifier: &str) -> PathBuf {
    compute_default_base_in(data_dir, database_identifier(identifier))
}

pub fn apply_pending_database_reset(dir: &Path) -> Result<Option<PathBuf>, String> {
    let marker = dir.join(DB_RESET_MARKER);
    if !marker.is_file() {
        return Ok(None);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let backup = dir.join(format!("{DB_FILENAME}.{stamp}.bak"));
    for suffix in ["", "-wal", "-shm"] {
        let source = dir.join(format!("{DB_FILENAME}{suffix}"));
        if !source.exists() {
            continue;
        }
        let target = dir.join(format!("{DB_FILENAME}.{stamp}.bak{suffix}"));
        std::fs::rename(&source, &target)
            .map_err(|error| format!("failed to move {} aside: {error}", source.display()))?;
    }
    std::fs::remove_file(&marker)
        .map_err(|error| format!("failed to clear the database reset marker: {error}"))?;
    Ok(Some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;

    #[test]
    fn a_reset_marker_moves_the_database_aside_once() {
        let dir = tempfile::tempdir().unwrap();
        for suffix in ["", "-wal", "-shm"] {
            std::fs::write(dir.path().join(format!("{DB_FILENAME}{suffix}")), b"data").unwrap();
        }
        assert_eq!(apply_pending_database_reset(dir.path()).unwrap(), None);
        std::fs::write(dir.path().join(DB_RESET_MARKER), b"").unwrap();

        let backup = apply_pending_database_reset(dir.path())
            .unwrap()
            .expect("database moved aside");

        assert!(backup.is_file());
        assert!(
            backup.with_extension("bak-wal").is_file() || {
                let name = format!("{}-wal", backup.file_name().unwrap().to_string_lossy());
                dir.path().join(name).is_file()
            }
        );
        assert!(!dir.path().join(DB_FILENAME).exists());
        assert!(!dir.path().join(DB_RESET_MARKER).exists());
        assert_eq!(apply_pending_database_reset(dir.path()).unwrap(), None);
    }

    fn relative(root: &Path, path: &Path) -> String {
        path.strip_prefix(root).unwrap().display().to_string()
    }

    #[test]
    fn channel_locations_golden() {
        let data = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        for (channel, base, database_dir, local_data_dir) in [
            (
                Channel::Dev,
                "app.wavesync.dev",
                "app.wavesync.dev",
                "app.wavesync.dev",
            ),
            (
                Channel::Staging,
                "app.wavesync.staging",
                "app.wavesync.staging",
                "app.wavesync.staging",
            ),
            (
                Channel::Nightly,
                "app.wavesync.nightly",
                "app.wavesync.stable",
                "app.wavesync.nightly",
            ),
            (
                Channel::Stable,
                "app.wavesync.stable",
                "app.wavesync.stable",
                "app.wavesync.stable",
            ),
        ] {
            let locations = Locations::resolve_in(
                data.path(),
                local.path(),
                channel.identifier(),
            );
            assert_eq!(locations.identifier, channel.identifier());
            assert_eq!(relative(data.path(), &locations.base), base, "{channel:?}");
            assert_eq!(
                relative(data.path(), &locations.database_dir),
                database_dir,
                "{channel:?}"
            );
            assert_eq!(
                relative(local.path(), &locations.local_data_dir),
                local_data_dir,
                "{channel:?}"
            );
            assert_eq!(locations.database(), locations.database_dir.join("app.db"));
        }
        assert_eq!(LAUNCH_LOCK_FILENAME, "launch.lock");
        assert_eq!(
            channel_lock_filename(STABLE_IDENTIFIER),
            "app.wavesync.stable.running.lock"
        );
        assert_eq!(DB_RESET_MARKER, "app.db.reset-requested");
        assert_eq!(STORE_FILENAME, "store.json");
    }

    #[test]
    fn app_data_and_cache_dirs_join_the_channel_identifier() {
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();

        for channel in Channel::ALL {
            let identifier = channel.identifier();
            assert_eq!(
                app_data_dir_in(data.path(), identifier),
                data.path().join(identifier)
            );
            assert_eq!(
                app_cache_dir_in(cache.path(), identifier),
                cache.path().join(identifier)
            );

            let resolved_data = app_data_dir(identifier).unwrap();
            let resolved_cache = app_cache_dir(identifier).unwrap();
            assert!(resolved_data.ends_with(identifier));
            assert!(resolved_cache.ends_with(identifier));

            let locations = Locations::resolve_in(
                data.path(),
                local.path(),
                identifier,
            );
            assert_eq!(locations.app_data_dir(), Some(resolved_data));
            assert_eq!(locations.app_cache_dir(), Some(resolved_cache));
        }
    }
}
