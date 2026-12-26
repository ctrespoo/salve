/// Cofre do aparelho. Guarda a sessão Matrix e a senha do banco local.
pub trait SecretStore: Send + Sync {
    /// `Ok(None)` quando não há nada guardado.
    ///
    /// # Errors
    /// Há um valor guardado que não pôde ser lido. Ele não pode ser tratado como ausente.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    /// Guarda uma cópia de um valor ilegível antes que ele seja sobrescrito.
    fn preserve(&self, _key: &str) {}
    /// # Errors
    /// Descrição técnica quando o sistema recusa a gravação.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&self, key: &str);
}

/// Arquivos cifrados com DPAPI: só o mesmo usuário do Windows consegue abrir.
#[cfg(windows)]
pub struct DpapiSecrets {
    dir: std::path::PathBuf,
}

#[cfg(windows)]
impl DpapiSecrets {
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, key: &str) -> std::path::PathBuf {
        self.dir.join(format!("{key}.dpapi"))
    }
}

#[cfg(windows)]
impl SecretStore for DpapiSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let sealed = match std::fs::read(self.path(key)) {
            Ok(sealed) => sealed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let plain = dpapi::transform(&sealed, false).ok_or_else(|| "DPAPI recusou decifrar".to_owned())?;
        String::from_utf8(plain).map(Some).map_err(|error| error.to_string())
    }

    fn preserve(&self, key: &str) {
        let path = self.path(key);
        if let Err(error) = std::fs::copy(&path, path.with_extension("ilegivel")) {
            log::warn!("cópia do segredo {key} não criada: {error}");
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let sealed =
            dpapi::transform(value.as_bytes(), true).ok_or_else(|| "DPAPI recusou cifrar".to_owned())?;
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        let path = self.path(key);
        let partial = path.with_extension("tmp");
        std::fs::write(&partial, sealed).map_err(|error| error.to_string())?;
        std::fs::rename(&partial, path).map_err(|error| error.to_string())
    }

    fn remove(&self, key: &str) {
        if let Err(error) = std::fs::remove_file(self.path(key))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("não foi possível apagar o segredo {key}: {error}");
        }
    }
}

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    /// Cifra (`protect`) ou decifra com a chave do usuário atual.
    pub(super) fn transform(input: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input.len()).ok()?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: `input` aponta para `cbData` bytes válidos, que a DPAPI só lê; os demais
        // ponteiros são nulos (opcionais) e `output` é preenchido pela chamada.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        // SAFETY: em caso de sucesso a DPAPI devolve `cbData` bytes alocados com `LocalAlloc`,
        // copiados aqui antes de liberar uma única vez.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Some(bytes)
        }
    }
}

/// `localStorage` da origem. Protege pouco em repouso: qualquer script da origem lê.
#[cfg(target_family = "wasm")]
#[derive(Default)]
pub struct BrowserSecrets;

#[cfg(target_family = "wasm")]
impl BrowserSecrets {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
}

#[cfg(target_family = "wasm")]
impl SecretStore for BrowserSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let storage = Self::storage().ok_or_else(|| "localStorage indisponível".to_owned())?;
        storage
            .get_item(&format!("salve.{key}"))
            .map_err(|_| "o navegador recusou ler o localStorage".to_owned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let storage = Self::storage().ok_or_else(|| "localStorage indisponível".to_owned())?;
        storage
            .set_item(&format!("salve.{key}"), value)
            .map_err(|_| "o navegador recusou gravar no localStorage".to_owned())
    }

    fn remove(&self, key: &str) {
        if let Some(storage) = Self::storage()
            && storage.remove_item(&format!("salve.{key}")).is_err()
        {
            log::warn!("não foi possível apagar o segredo {key}");
        }
    }
}
