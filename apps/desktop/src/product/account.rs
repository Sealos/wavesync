use gpui::App;

/// Wavesync has no plans: every feature that runs on this Mac is available.
pub fn is_pro(_: &App) -> bool {
    true
}

pub fn is_paid(_: &App) -> bool {
    true
}
