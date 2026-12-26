//! Preferências do aparelho em um arquivo JSON.

use std::{cell::RefCell, collections::BTreeMap, fs, io, path::PathBuf};

pub struct Settings {
    path: PathBuf,
    values: RefCell<BTreeMap<String, String>>,
}

impl Settings {
    /// Um arquivo ilegível é guardado como `.bak` e substituído por preferências novas.
    pub fn load(path: PathBuf) -> Self {
        let values = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::warn!("preferências ilegíveis, recomeçando: {error}");
                if let Err(error) = fs::rename(&path, path.with_extension("json.bak")) {
                    log::warn!("não foi possível guardar o arquivo antigo: {error}");
                }
                BTreeMap::new()
            }),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::warn!("não foi possível ler as preferências: {error}");
                }
                BTreeMap::new()
            }
        };
        Self { path, values: RefCell::new(values) }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values.borrow().get(key).cloned()
    }

    pub fn set(&self, key: &str, value: &str) {
        {
            let mut values = self.values.borrow_mut();
            if values.get(key).is_some_and(|old| old == value) {
                return;
            }
            values.insert(key.to_owned(), value.to_owned());
        }
        if let Err(error) = self.save() {
            log::warn!("não foi possível salvar as preferências: {error}");
        }
    }

    /// Grava ao lado e renomeia, para nunca deixar o arquivo pela metade.
    fn save(&self) -> io::Result<()> {
        if let Some(directory) = self.path.parent() {
            fs::create_dir_all(directory)?;
        }
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(&*self.values.borrow())?)?;
        fs::rename(temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart_and_a_corrupted_file() {
        let directory = std::env::temp_dir().join(format!("salve-settings-test-{}", std::process::id()));
        let path = directory.join("settings.json");
        Settings::load(path.clone()).set("tema", "claro");
        assert_eq!(Settings::load(path.clone()).get("tema").as_deref(), Some("claro"));

        fs::write(&path, b"{quebrado").unwrap();
        let settings = Settings::load(path.clone());
        assert_eq!(settings.get("tema"), None);
        assert!(path.with_extension("json.bak").exists());
        settings.set("tema", "escuro");
        assert_eq!(Settings::load(path).get("tema").as_deref(), Some("escuro"));
        fs::remove_dir_all(directory).unwrap();
    }
}
