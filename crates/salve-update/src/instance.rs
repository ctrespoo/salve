use std::{fs::File, path::Path};

/// Diz se esta é a única instância aberta da instalação em `root`. Aplicar uma atualização encerra
/// todos os processos da pasta, inclusive uma chamada em outra janela.
///
/// Cada instância fica com uma trava compartilhada até o processo terminar.
pub(crate) fn register(root: &Path) -> bool {
    let path = root.join("salve-running.lock");
    let file = match File::options().create(true).truncate(false).read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(error) => {
            log::warn!("sem trava de instância em {}: {error}", path.display());
            return false;
        }
    };
    let alone = file.try_lock().is_ok();
    if alone && let Err(error) = file.unlock() {
        log::warn!("não foi possível liberar a trava exclusiva: {error}");
    }
    // Bloqueia em vez de tentar: outra instância que abre junto segura a trava exclusiva só por um
    // instante, e sem a compartilhada esta janela ficaria invisível para as próximas.
    if let Err(error) = file.lock_shared() {
        log::warn!("sem trava compartilhada de instância: {error}");
    }
    // O sistema libera a trava quando o processo termina.
    std::mem::forget(file);
    alone
}
