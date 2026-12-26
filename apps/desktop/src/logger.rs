//! Log em arquivo, com rotação por tamanho e sem segredos.

use std::{
    borrow::Cow,
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const KEPT_FILES: u32 = 3;
const SECRETS: &[&str] = &[
    "access_token",
    "refresh_token",
    "openid_token",
    "loginToken",
    "token",
    "secret",
    "client_secret",
    "password",
    "recovery_key",
    "code",
    "state",
    "jwt",
    "Bearer",
];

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

    /// `salve.log` vira `salve.1.log`, e assim por diante. O mais antigo some.
    fn rotate(&mut self) {
        self.file = None;
        for index in (1..KEPT_FILES).rev() {
            let from = if index == 1 {
                self.path.clone()
            } else {
                self.path.with_extension(format!("{}.log", index - 1))
            };
            // Arquivos que ainda não existem não são um erro.
            let _ = fs::rename(from, self.path.with_extension(format!("{index}.log")));
        }
        self.written = fs::metadata(&self.path).map_or(0, |meta| meta.len());
    }
}

struct Logger(Mutex<Rotating>);

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // Bibliotecas só avisam: em níveis menores elas registram URLs e conteúdo de pedidos.
        let ours = metadata.target().starts_with("salve") || metadata.target().starts_with("velopack");
        metadata.level() <= if ours { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let line = format!(
            "{} {} {}: {}\n",
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            record.target(),
            redact(&message)
        );
        // Se o disco falhar não há onde registrar o problema.
        let _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).write_line(&line);
    }

    fn flush(&self) {}
}

/// Troca por `***` o valor que acompanha um nome sensível (`token=x`, `"password":"x"`, `Bearer x`).
pub fn redact(message: &str) -> Cow<'_, str> {
    let mut text = Cow::Borrowed(message);
    for name in SECRETS {
        let mut from = 0;
        while let Some(found) = text[from..].find(name) {
            let start = from + found;
            let after = start + name.len();
            from = after;
            // `code` não casa dentro de `decode` nem de `errcode`.
            if text[..start].ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let rest = &text[after..];
            let separators = rest.len() - rest.trim_start_matches(['"', '\'', ':', '=', ' ']).len();
            let separator = &rest[..separators];
            let assigned = separator.contains(['=', ':']) || (*name == "Bearer" && separator == " ");
            if !assigned {
                continue;
            }
            let value = after + separators;
            let length = text[value..]
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ')' | '}' | ';'))
                .unwrap_or(text.len() - value);
            if length > 0 {
                text.to_mut().replace_range(value..value + length, "***");
                from = value + 3;
            }
        }
    }
    text
}

/// Instala o log e passa a registrar os pânicos. Só a primeira chamada vale.
pub fn init(directory: &Path) -> io::Result<()> {
    static LOGGER: OnceLock<Logger> = OnceLock::new();
    fs::create_dir_all(directory)?;
    let logger =
        LOGGER.get_or_init(|| Logger(Mutex::new(Rotating::new(directory.join("salve.log"), MAX_BYTES))));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!(target: "salve", "pânico: {info}");
            previous(info);
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_secrets_and_keeps_the_rest() {
        assert_eq!(redact("GET /cb?code=abc123&state=xyz done"), "GET /cb?code=***&state=*** done");
        assert_eq!(redact(r#"{"password":"hunter2","user":"ana"}"#), r#"{"password":"***","user":"ana"}"#);
        assert_eq!(redact("Authorization: Bearer syt_abc.def"), "Authorization: Bearer ***");
        assert_eq!(redact("M_UNKNOWN errcode=1 decode: ok"), "M_UNKNOWN errcode=1 decode: ok");
        assert_eq!(redact("status code 404"), "status code 404");
    }

    #[test]
    fn rotates_and_keeps_a_bounded_number_of_files() {
        let directory = std::env::temp_dir().join(format!("salve-log-test-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut log = Rotating::new(directory.join("salve.log"), 16);
        for index in 0..10 {
            log.write_line(&format!("linha número {index}\n")).unwrap();
        }
        let mut names: Vec<_> =
            fs::read_dir(&directory).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["salve.1.log", "salve.2.log", "salve.log"]);
        assert_eq!(fs::read_to_string(directory.join("salve.log")).unwrap(), "linha número 9\n");
        fs::remove_dir_all(directory).unwrap();
    }
}
