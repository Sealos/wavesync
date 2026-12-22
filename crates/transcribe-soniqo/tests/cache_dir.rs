#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use transcribe_soniqo::{CACHE_DIR_ENV, SoniqoModel, model_cache_dir};

// The only test in this binary: it changes the process environment.
#[test]
fn swift_keeps_models_in_the_configured_folder() {
    let root = std::env::temp_dir().join(format!("wavesync-soniqo-cache-{}", std::process::id()));
    // SAFETY: this binary runs one test, and no Swift code has started yet.
    unsafe { std::env::set_var(CACHE_DIR_ENV, &root) };

    for model in SoniqoModel::selectable() {
        let directory = model_cache_dir(*model).unwrap();
        assert!(
            directory.starts_with(root.join("qwen3-speech")),
            "{} is outside {}",
            directory.display(),
            root.display()
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}
