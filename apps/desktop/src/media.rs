//! Vídeos recebidos, abertos no reprodutor padrão do Windows.

use crate::{mime, system};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash as _, Hasher as _},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

pub struct VideoCache {
    directory: PathBuf,
}

impl VideoCache {
    /// Apaga o que sobrou da execução anterior: o que veio de conversas cifradas não se acumula.
    pub fn new(directory: PathBuf) -> Self {
        if let Err(error) = fs::remove_dir_all(&directory)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("não foi possível limpar os vídeos anteriores: {error}");
        }
        Self { directory }
    }

    /// `None` quando o tipo informado não é de vídeo. O nome do arquivo vem só do ID.
    pub fn path(&self, id: &str, mime_type: &str) -> Option<PathBuf> {
        let extension = mime::video_extension(mime_type)?;
        let mut hasher = DefaultHasher::new();
        id.hash(&mut hasher);
        Some(self.directory.join(format!("video-{:016x}.{extension}", hasher.finish())))
    }

    pub fn open(&self, id: &str, mime_type: &str, bytes: Arc<[u8]>) {
        let Some(path) = self.path(id, mime_type) else {
            return log::warn!("tipo de vídeo recusado: {mime_type}");
        };
        let spawned =
            thread::Builder::new().name("salve-video".into()).spawn(move || match store(&path, &bytes) {
                Ok(()) => system::open_file(&path),
                Err(error) => log::warn!("não foi possível gravar o vídeo: {error}"),
            });
        if let Err(error) = spawned {
            log::warn!("não foi possível abrir o vídeo: {error}");
        }
    }
}

fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Já gravado nesta execução; reescrever falharia com o reprodutor segurando o arquivo.
    if fs::metadata(path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
        return Ok(());
    }
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(path, bytes)?;
    mark_downloaded(path);
    Ok(())
}

/// Marca o arquivo como vindo da internet, como um download de navegador: o Windows passa a
/// avisar antes de executar o que outra pessoa mandou.
pub fn mark_downloaded(path: &Path) {
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    if let Err(error) = fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        log::warn!("o volume não guarda a origem do arquivo: {error}");
    }
}
