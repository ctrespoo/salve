//! Seletores de arquivo do Windows.

use crate::{media, mime, window::Window};
use futures_channel::oneshot;
use salve_api::{Failure, FailureKind, FileFilter, LocalFuture, Upload};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

/// O arquivo inteiro vai para a memória, então há um teto muito acima do que os provedores aceitam.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Disco fora da thread da interface.
fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> LocalFuture<Result<T, Failure>> {
    let (done, result) = oneshot::channel();
    let spawned = thread::Builder::new().name("salve-arquivo".into()).spawn(move || {
        // Quem pediu pode ter fechado a tela.
        let _ = done.send(work());
    });
    Box::pin(async move {
        spawned.map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
        result.await.map_err(|_| Failure::new(FailureKind::Unexpected, "a leitura do arquivo parou"))?
    })
}

fn read(path: &Path) -> Result<Upload, Failure> {
    let storage = |error: std::io::Error| Failure::new(FailureKind::Storage, error.to_string());
    if fs::metadata(path).map_err(storage)?.len() > MAX_BYTES {
        return Err(Failure::new(
            FailureKind::FileTooLarge { limit_bytes: Some(MAX_BYTES) },
            "arquivo grande demais para carregar",
        ));
    }
    Ok(Upload {
        file_name: path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default().into(),
        mime: mime::from_path(path).into(),
        bytes: Arc::from(fs::read(path).map_err(storage)?),
    })
}

/// Arquivos cujo caminho já se conhece, como os arrastados para a janela.
pub fn read_all(paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
    blocking(move || paths.iter().map(|path| read(path)).collect())
}

pub fn pick(
    window: Option<Window>,
    filter: FileFilter,
    multiple: bool,
) -> LocalFuture<Result<Vec<Upload>, Failure>> {
    let mut dialog = rfd::AsyncFileDialog::new();
    if let Some(window) = &window {
        dialog = dialog.set_parent(window);
    }
    // O nome do filtro aparece na lista do sistema; as extensões já dizem do que se trata.
    dialog = match filter {
        FileFilter::Any => dialog,
        FileFilter::Images => dialog.add_filter("PNG, JPG, GIF, WebP", mime::IMAGES),
        FileFilter::ImagesAndVideos => {
            let extensions: Vec<&str> = mime::IMAGES.iter().chain(mime::VIDEOS).copied().collect();
            dialog.add_filter("PNG, JPG, MP4, WebM", &extensions)
        }
    };
    // O diálogo abre já nesta chamada, dentro do gesto da pessoa.
    let chosen: LocalFuture<Vec<rfd::FileHandle>> = if multiple {
        let picking = dialog.pick_files();
        Box::pin(async move { picking.await.unwrap_or_default() })
    } else {
        let picking = dialog.pick_file();
        Box::pin(async move { picking.await.into_iter().collect() })
    };
    Box::pin(async move {
        let chosen = chosen.await;
        blocking(move || chosen.iter().map(|file| read(file.path())).collect()).await
    })
}

pub fn save(window: Option<Window>, file: Upload) -> LocalFuture<Result<(), Failure>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_file_name(mime::safe_file_name(&file.file_name));
    if let Some(window) = &window {
        dialog = dialog.set_parent(window);
    }
    let picking = dialog.save_file();
    Box::pin(async move {
        // Cancelar não é uma falha.
        let Some(target) = picking.await else { return Ok(()) };
        blocking(move || {
            fs::write(target.path(), &file.bytes)
                .map_err(|error| Failure::new(FailureKind::Storage, error.to_string()))?;
            media::mark_downloaded(target.path());
            Ok(())
        })
        .await
    })
}
