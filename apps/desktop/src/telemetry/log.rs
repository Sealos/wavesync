use std::io::{self, Write};
use std::sync::LazyLock;

use regex::Regex;
use tracing_subscriber::fmt::MakeWriter;

static EMAIL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}").expect("valid regex")
});
static IP_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").expect("valid regex"));
static IPV6_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:[0-9a-fA-F]{1,4}:){2,7}[0-9a-fA-F]{1,4}\b").expect("valid regex")
});
static UUID_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
        .expect("valid regex")
});
static SECRET_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(bearer\s+|api[_ -]?key[=:]\s*|token[=:]\s*)[a-z0-9._~+/=-]{8,}")
        .expect("valid regex")
});

fn redact_sensitive_text(value: &str, home_dir: Option<&str>) -> String {
    let mut redacted = value.to_string();
    if let Some(home) = home_dir {
        redacted = redacted.replace(home, "[HOME]");
    }
    redacted = EMAIL_REGEX
        .replace_all(&redacted, "[EMAIL_REDACTED]")
        .into_owned();
    redacted = IP_REGEX
        .replace_all(&redacted, "[IP_REDACTED]")
        .into_owned();
    redacted = IPV6_REGEX
        .replace_all(&redacted, "[IP_REDACTED]")
        .into_owned();
    redacted = UUID_REGEX
        .replace_all(&redacted, "[ID_REDACTED]")
        .into_owned();
    SECRET_REGEX
        .replace_all(&redacted, "$1[SECRET_REDACTED]")
        .into_owned()
}

pub struct RedactingWriter<W: Write> {
    inner: W,
    buffer: Vec<u8>,
    home_dir: Option<String>,
}

impl<W: Write> RedactingWriter<W> {
    pub fn new(inner: W) -> Self {
        Self::with_home_dir(
            inner,
            dirs::home_dir().map(|path| path.to_string_lossy().into_owned()),
        )
    }

    fn with_home_dir(inner: W, home_dir: Option<String>) -> Self {
        Self {
            inner,
            buffer: Vec::with_capacity(1024),
            home_dir,
        }
    }

    fn flush_buffer(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&self.buffer);
        if !anlg_user_error::is_user_error_text(&line) {
            let redacted = redact_sensitive_text(&line, self.home_dir.as_deref());
            self.inner.write_all(redacted.as_bytes())?;
        }
        self.buffer.clear();
        Ok(())
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for &byte in buf {
            self.buffer.push(byte);
            if byte == b'\n' {
                self.flush_buffer()?;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_buffer()?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        let _ = self.flush_buffer();
    }
}

pub struct RedactingStderr;

impl<'a> MakeWriter<'a> for RedactingStderr {
    type Writer = RedactingWriter<io::StderrLock<'a>>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter::new(io::stderr().lock())
    }
}

pub fn redacting_stderr() -> RedactingStderr {
    RedactingStderr
}

/// A subscriber that collects the `ERROR` events Wavesync logs while it is the current one.
#[cfg(test)]
pub(crate) fn captured_errors() -> (
    tracing::Dispatch,
    std::sync::Arc<std::sync::Mutex<Vec<LoggedError>>>,
) {
    // tracing caches a log line as disabled when it first runs with no subscriber at all, which
    // would hide it from a test that captures it later in the same process.
    static LISTENER: std::sync::Once = std::sync::Once::new();
    LISTENER.call_once(|| {
        let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry());
        tracing::callsite::rebuild_interest_cache();
    });
    use tracing_subscriber::layer::SubscriberExt as _;

    let errors = std::sync::Arc::default();
    let layer = ErrorLayer(std::sync::Arc::clone(&errors));
    (
        tracing::Dispatch::new(tracing_subscriber::registry().with(layer)),
        errors,
    )
}

#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct LoggedError {
    pub location: String,
    pub fields: std::collections::BTreeMap<&'static str, String>,
}

#[cfg(test)]
impl LoggedError {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }
}

#[cfg(test)]
struct ErrorLayer(std::sync::Arc<std::sync::Mutex<Vec<LoggedError>>>);

#[cfg(test)]
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for ErrorLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Fields<'a>(&'a mut LoggedError);
        impl tracing::field::Visit for Fields<'_> {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.fields.insert(field.name(), value.to_owned());
            }

            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.fields.insert(field.name(), format!("{value:?}"));
            }
        }

        let metadata = event.metadata();
        if *metadata.level() != tracing::Level::ERROR
            || !metadata.target().starts_with("desktop_gpui")
        {
            return;
        }
        let mut error = LoggedError {
            location: format!(
                "{}:{}",
                metadata.module_path().unwrap_or_default(),
                metadata.line().unwrap_or_default()
            ),
            ..LoggedError::default()
        };
        event.record(&mut Fields(&mut error));
        self.0.lock().unwrap().push(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacting_writer_strips_pii_and_suppresses_user_errors() {
        let mut out = Vec::new();
        {
            let mut writer = RedactingWriter::with_home_dir(&mut out, Some("/Users/alice".into()));
            writeln!(
                writer,
                "WARN sync failed for alice@example.com at /Users/alice/notes/secret"
            )
            .unwrap();
            writeln!(writer, "ERROR insufficient_quota: please upgrade").unwrap();
            writer.flush().unwrap();
        }
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("[EMAIL_REDACTED]"));
        assert!(text.contains("[HOME]/notes/secret"));
        assert!(!text.contains("alice@example.com"));
        assert!(!text.contains("insufficient_quota"));
    }
}
