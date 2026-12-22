//! Nothing about how Wavesync is used leaves this Mac. Events are dropped here, and failures are
//! only written to the local log, by cause and never with their text.

mod log;
mod reason;

use std::sync::LazyLock;
use std::time::Instant;

use serde_json::Value;

#[cfg(test)]
pub(crate) use log::{LoggedError, captured_errors};
pub use log::{RedactingStderr, redacting_stderr};
pub use reason::{
    coverage_properties, failure_code_properties, failure_properties, failure_properties_text,
    is_retryable, setup_reason,
};

static PROCESS_START: LazyLock<Instant> = LazyLock::new(Instant::now);

pub fn mark_process_start() {
    LazyLock::force(&PROCESS_START);
}

pub fn app_start_ms() -> u64 {
    PROCESS_START.elapsed().as_millis() as u64
}

pub fn track(_event: impl Into<String>, _props: &[(&str, Value)]) {}

pub fn capture_operational_error(
    operation: &'static str,
    stage: Option<&'static str>,
    error: &str,
    provider: Option<&str>,
    status_code: Option<u16>,
) {
    capture_operational_error_with_status_and_code(
        operation,
        stage,
        error,
        provider,
        status_code,
        None,
    );
}

pub fn capture_operational_error_with_code(
    operation: &'static str,
    stage: Option<&'static str>,
    error: &str,
    provider: Option<&str>,
    error_code: Option<&'static str>,
) {
    capture_operational_error_with_status_and_code(
        operation, stage, error, provider, None, error_code,
    );
}

pub fn capture_operational_error_with_status_and_code(
    operation: &'static str,
    stage: Option<&'static str>,
    error: &str,
    provider: Option<&str>,
    status_code: Option<u16>,
    error_code: Option<&'static str>,
) {
    if anlg_user_error::is_user_error_text(error) || anlg_user_error::is_ignored_error_text(error) {
        return;
    }
    let error_code = error_code.unwrap_or_else(|| reason::error_code_text(error));
    tracing::error!(
        operation,
        stage,
        error_code,
        provider,
        status_code,
        "operation failed"
    );
}

/// No-op entry points `main.rs` still calls. Remove them together with those calls.
pub fn load_startup_consent(_database: &std::path::Path) -> (bool, bool) {
    (false, false)
}

pub fn set_telemetry_enabled(_: bool) {}

pub fn set_crash_reporting_enabled(_: bool) {}

pub fn init_sentry(_: Option<anlg_desktop_identity::Channel>) -> Option<Box<dyn std::any::Any>> {
    None
}

pub fn init_analytics(
    _: Option<anlg_desktop_identity::Channel>,
    _: Option<std::sync::Arc<anlg_desktop_identity::store_json::StoreJson>>,
) {
}

pub fn sentry_tracing_layer() -> tracing_subscriber::layer::Identity {
    tracing_subscriber::layer::Identity::new()
}

pub fn start_hang_detection(_: &mut gpui::App) {}

pub fn close_sentry(_: std::time::Duration) {}
