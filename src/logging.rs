use std::{env, error::Error, fmt, io::Write, sync::OnceLock};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use log::{Level, LevelFilter, Log, Metadata, Record};
use tokio::sync::watch;

pub(crate) fn resource(id: impl fmt::Display, name: Option<&str>) -> String {
    match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => format!("{name:?} ({id})"),
        None => id.to_string(),
    }
}

pub(crate) fn cause(error: &dyn Error) -> impl fmt::Display + '_ {
    struct Chain<'a>(&'a dyn Error);

    impl fmt::Display for Chain<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let mut previous = self.0.to_string();
            f.write_str(&previous)?;
            let mut source = self.0.source();
            while let Some(error) = source {
                let message = error.to_string();
                if message != previous {
                    write!(f, ": {message}")?;
                    previous = message;
                }
                source = error.source();
            }
            Ok(())
        }
    }

    Chain(error)
}

#[derive(Debug)]
pub(crate) struct Failure {
    action: String,
    source: Box<dyn Error + Send + Sync>,
}

impl Failure {
    pub(crate) fn new(
        action: impl Into<String>,
        source: impl Into<Box<dyn Error + Send + Sync>>,
    ) -> Self {
        Self {
            action: action.into(),
            source: source.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.action)
    }
}

impl Error for Failure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.source.as_ref())
    }
}

pub(crate) fn docker_error(error: &crate::protocol::DockerError) -> String {
    let message = docker_diagnostic(&error.message);
    if message.is_empty() {
        format!("{:?} (code {})", error.code(), error.code)
    } else {
        format!("{:?} (code {}): {message}", error.code(), error.code)
    }
}

pub(crate) fn docker_diagnostic(message: &str) -> String {
    // Docker registry failures can include a signed URL. Keep its scheme and host.
    let message = message
        .split_whitespace()
        .map(|word| {
            let Some(scheme) = word.find("://") else {
                return word.to_owned();
            };
            let start = word[..scheme]
                .rfind(|c: char| !c.is_ascii_alphanumeric())
                .map_or(0, |index| index + 1);
            url::Url::parse(word[start..].trim_end_matches(['"', '\'', ')', ']', ',', ';']))
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
                .map_or_else(
                    || "[URL omitted]".to_owned(),
                    |url| url.origin().ascii_serialization(),
                )
        })
        .collect::<Vec<_>>()
        .join(" ");
    message.chars().take(512).collect()
}

struct Logger(watch::Receiver<Tz>);

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
            && metadata.target().split("::").next() == Some(env!("CARGO_CRATE_NAME"))
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let zone = *self.0.borrow();
            let module = record
                .module_path()
                .unwrap_or(record.target())
                .rsplit("::")
                .next()
                .unwrap_or("main");
            let line = format_line(Utc::now(), zone, record.level(), module, *record.args());
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
    }

    fn flush(&self) {}
}

pub fn init(zone: Tz) -> watch::Sender<Tz> {
    static LOGGER: OnceLock<Logger> = OnceLock::new();
    let (zone, receiver) = watch::channel(zone);
    let level = env::var("NODEYE_LOG_LEVEL").ok();
    let filter = level.as_deref().map(str::parse::<LevelFilter>).transpose();
    log::set_logger(LOGGER.get_or_init(|| Logger(receiver))).expect("initialize Nodeye logger");
    log::set_max_level(
        filter
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .unwrap_or(LevelFilter::Info),
    );
    if filter.is_err() {
        log::warn!("Invalid NODEYE_LOG_LEVEL; using INFO");
    }
    zone
}

pub fn format_line(
    now: DateTime<Utc>,
    zone: Tz,
    level: Level,
    module: &str,
    message: std::fmt::Arguments<'_>,
) -> String {
    let timestamp = now.with_timezone(&zone).format("%Y-%m-%d %H:%M:%S");
    let message = message.to_string().replace(['\r', '\n', '\u{1b}'], " ");
    format!("{timestamp} {level} [{module}] {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_names_next_to_resource_ids_and_escapes_control_characters() {
        assert_eq!(
            resource("abc", Some("Office\nServer")),
            r#""Office\nServer" (abc)"#
        );
        assert_eq!(resource("abc", None), "abc");
    }

    #[test]
    fn reports_the_operation_and_each_underlying_error() {
        let error = Failure::new(
            "Open database",
            Failure::new("Acquire installation lock", "Permission denied"),
        );
        assert_eq!(
            cause(&error).to_string(),
            "Open database: Acquire installation lock: Permission denied"
        );
    }

    #[test]
    fn keeps_docker_failure_details_without_registry_credentials() {
        let error = crate::protocol::DockerError {
            code: crate::protocol::DockerErrorCode::EngineFailure as i32,
            message: "Get \"https://user:password@registry.example.com/image?token=secret\": 401 Unauthorized".into(),
        };
        assert_eq!(
            docker_error(&error),
            "EngineFailure (code 5): Get https://registry.example.com 401 Unauthorized"
        );
    }

    #[test]
    fn formats_single_line_in_the_configured_zone_with_daylight_saving() {
        let now = "2025-07-01T01:02:03Z".parse().unwrap();
        let line = format_line(
            now,
            Tz::America__New_York,
            Level::Warn,
            "session",
            format_args!("Connection lost\nWill retry"),
        );
        assert_eq!(
            line,
            "2025-06-30 21:02:03 WARN [session] Connection lost Will retry"
        );
    }
}
