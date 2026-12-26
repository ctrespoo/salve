//! Aplicativo mínimo para testar instalação e atualização de ponta a ponta, sem a interface.
//!
//! Compile com `SALVE_UPDATE_URL` e `SALVE_UPDATE_PUBKEY`, empacote com `vpk` usando um id de
//! teste (nunca `Salve`) e instale. O registro vai para o arquivo de `PROBE_LOG`.
//! `PROBE_PERIOD_SECS` e `PROBE_RUN_SECS` encurtam o ciclo. Com `PROBE_APPLY`, pede o reinício
//! assim que houver uma atualização pronta, como o botão das configurações.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    probe::run();
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod probe {
    use salve_api::{UpdateState, Updater};
    use salve_update::{StartupStep, Timing, bootstrap_with};
    use std::{
        io::Write,
        thread::sleep,
        time::{Duration, Instant},
    };

    struct FileLog;

    impl log::Log for FileLog {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() <= log::Level::Info && !metadata.target().starts_with("ureq")
        }

        fn log(&self, record: &log::Record) {
            let Some(path) = std::env::var_os("PROBE_LOG") else { return };
            if !self.enabled(record.metadata()) {
                return;
            }
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                // Sem onde registrar uma falha do próprio registro.
                let _ = writeln!(file, "[{}] {} {}", std::process::id(), record.level(), record.args());
            }
        }

        fn flush(&self) {}
    }

    fn seconds(name: &str, default: u64) -> Duration {
        Duration::from_secs(std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default))
    }

    pub(super) fn run() {
        if log::set_logger(&FileLog).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        let timing = Timing { period: seconds("PROBE_PERIOD_SECS", 1800), ..Timing::default() };
        let updates = bootstrap_with(timing);
        log::info!("PROBE start version={:?}", updates.installed_version());

        let mut last = None;
        loop {
            let step = updates.startup_step();
            if last.as_ref() != Some(&step) {
                log::info!("PROBE splash {step:?}");
                last = Some(step.clone());
            }
            match step {
                StartupStep::Checking | StartupStep::Downloading { .. } => sleep(Duration::from_millis(50)),
                StartupStep::Restarting => {
                    updates.restart_and_apply();
                    break;
                }
                StartupStep::Done => break,
            }
        }

        log::info!("PROBE window version={:?} state={:?}", updates.installed_version(), updates.state());
        let until = Instant::now() + seconds("PROBE_RUN_SECS", 2);
        let mut state = updates.state();
        while Instant::now() < until {
            sleep(Duration::from_millis(100));
            let now = updates.state();
            if now != state {
                log::info!("PROBE state {now:?}");
                state = now;
            }
            // Uma vez só por execução: a variável não sobrevive à tentativa que falhar.
            if matches!(state, UpdateState::Ready { .. }) && std::env::var_os("PROBE_APPLY").is_some() {
                log::info!("PROBE apply");
                updates.restart_and_apply();
                break;
            }
        }
        log::info!("PROBE exit state={state:?}");
    }
}
