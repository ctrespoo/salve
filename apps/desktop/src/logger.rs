//! Size-rotated local diagnostics. Keep only static application messages, build
//! version and source location. Never format a record's dynamic arguments or
//! include structured fields, panic contents or third-party request logs.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const KEPT_FILES: u32 = 3;
fn application(target: &str) -> bool {
    matches!(
        target.split("::").next(),
        Some(
            "salve"
                | "salve_desktop"
                | "salve_core"
                | "salve_api"
                | "salve_calls"
                | "salve_ui"
                | "salve_update"
                | "salve_i18n"
        )
    )
}

fn entry(record: &log::Record<'_>) -> Option<String> {
    let module = record.module_path_static().filter(|name| application(name))?;
    let message = record.args().as_str().unwrap_or("Dynamic details omitted");
    Some(format!(
        "{} {} {} {}:{} {}\n",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f"),
        env!("CARGO_PKG_VERSION"),
        record.level(),
        module,
        record.line().unwrap_or_default(),
        message,
    ))
}

struct Rotating {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    limit: u64,
}

impl Rotating {
    fn new(path: PathBuf, limit: u64) -> Self {
        let written = fs::metadata(&path).map_or(0, |meta| meta.len());
        Self { path, file: None, written, limit }
    }

    fn write_line(&mut self, line: &str) -> io::Result<()> {
        if self.written + line.len() as u64 > self.limit && self.written > 0 {
            self.rotate();
        }
        if self.file.is_none() {
            self.file = Some(OpenOptions::new().create(true).append(true).open(&self.path)?);
        }
        if let Some(file) = &mut self.file {
            file.write_all(line.as_bytes())?;
            self.written += line.len() as u64;
        }
        Ok(())
    }

    /// Rotate `salve.log` into `salve.1.log` and so on, dropping the oldest generation.
    fn rotate(&mut self) {
        self.file = None;
        for index in (1..KEPT_FILES).rev() {
            let from = if index == 1 {
                self.path.clone()
            } else {
                self.path.with_extension(format!("{}.log", index - 1))
            };
            // Missing files are normal during the first rotations.
            let _ = fs::rename(from, self.path.with_extension(format!("{index}.log")));
        }
        self.written = fs::metadata(&self.path).map_or(0, |meta| meta.len());
    }
}

struct Logger(Mutex<Rotating>);

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info && application(metadata.target())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let Some(line) = entry(record) else { return };
        // A disk failure leaves no place to log the problem.
        let _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).write_line(&line);
    }

    fn flush(&self) {}
}

/// Install the logger and panic hook. Subsequent calls have no effect.
pub fn init(directory: &Path) -> io::Result<()> {
    static LOGGER: OnceLock<Logger> = OnceLock::new();
    fs::create_dir_all(directory)?;
    let logger =
        LOGGER.get_or_init(|| Logger(Mutex::new(Rotating::new(directory.join("salve.log"), MAX_BYTES))));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!(target: "salve", "Unhandled application panic");
            previous(info);
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_login_and_conversation_data_never_enter_the_log() {
        for sensitive in [
            r#"{"password":"a long \"quoted\" phrase"}"#,
            "authorization: bearer private",
            "https://example.test/join?code=123#private",
            "A private message\r\nforged entry",
            "a recovery phrase with spaces",
        ] {
            let input = sensitive.to_owned();
            let line = entry(
                &log::Record::builder()
                    .module_path_static(Some("salve_core::session"))
                    .args(format_args!("Login failed: {input}"))
                    .line(Some(91))
                    .build(),
            )
            .unwrap();
            assert!(line.ends_with("salve_core::session:91 Dynamic details omitted\n"));
            assert_eq!(line.lines().count(), 1);
        }
    }

    #[test]
    fn only_static_application_diagnostics_are_kept() {
        let mut record = log::Record::builder();
        record.args(format_args!("Could not load session")).line(Some(23));
        assert!(entry(&record.build()).is_none());
        record.module_path_static(Some("network::library"));
        assert!(entry(&record.build()).is_none());
        record.module_path_static(Some("salve_core::auth"));
        assert!(entry(&record.build()).unwrap().ends_with("salve_core::auth:23 Could not load session\n"));
        assert!(application("salve"));
        assert!(!application("salve_other::request"));
    }

    #[test]
    fn rotates_and_keeps_a_bounded_number_of_files() {
        let directory = std::env::temp_dir().join(format!("salve-log-test-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut log = Rotating::new(directory.join("salve.log"), 16);
        for index in 0..10 {
            log.write_line(&format!("line number {index}\n")).unwrap();
        }
        let mut names: Vec<_> =
            fs::read_dir(&directory).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["salve.1.log", "salve.2.log", "salve.log"]);
        assert_eq!(fs::read_to_string(directory.join("salve.log")).unwrap(), "line number 9\n");
        fs::remove_dir_all(directory).unwrap();
    }
}
