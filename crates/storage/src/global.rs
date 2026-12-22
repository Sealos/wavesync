use std::path::{Path, PathBuf};

pub const VAULT_CONFIG_FILENAME: &str = "global.json";

pub fn compute_vault_config_path(base: &Path) -> PathBuf {
    base.join(VAULT_CONFIG_FILENAME)
}

pub fn compute_default_base(bundle_id: &str) -> Option<PathBuf> {
    let data_dir = dirs::data_dir()?;
    Some(compute_default_base_in(&data_dir, bundle_id))
}

pub fn compute_default_base_in(data_dir: &Path, bundle_id: &str) -> PathBuf {
    data_dir.join(bundle_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_anarlog_install_on_the_same_mac_is_never_used() {
        let data = tempfile::tempdir().unwrap();
        for folder in ["anarlog", "hyprnote", "com.hyprnote.stable"] {
            std::fs::create_dir(data.path().join(folder)).unwrap();
            std::fs::write(data.path().join(folder).join("app.db"), "someone else's").unwrap();
        }

        assert_eq!(
            compute_default_base_in(data.path(), "app.wavesync.stable"),
            data.path().join("app.wavesync.stable")
        );
    }
}
