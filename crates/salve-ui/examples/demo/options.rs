//! Read scenario flags once. Keep older SALVE_DEMO commands working.
use std::{collections::HashSet, sync::OnceLock};

pub(super) fn language() -> salve_i18n::Language {
    salve_i18n::Language::ALL.iter().copied().find(|language| flag(language.tag())).unwrap_or_default()
}

pub(super) fn flag(name: &str) -> bool {
    static FLAGS: OnceLock<HashSet<String>> = OnceLock::new();
    FLAGS
        .get_or_init(|| {
            let extra = std::env::var("SALVE_DEMO").unwrap_or_default();
            std::env::args()
                .skip(1)
                .chain(extra.split_whitespace().map(str::to_owned))
                .map(|arg| match alias(&arg) {
                    Some(english) => english.to_owned(),
                    None => arg,
                })
                .collect()
        })
        .contains(name)
}

fn alias(value: &str) -> Option<&'static str> {
    Some(match value {
        "aberta" => "unencrypted",
        "abertura" => "splash",
        "ancora" => "anchor",
        "anexo" => "upload-failure",
        "apagar" => "delete",
        "aparelho" => "device",
        "arquivadas" => "archived",
        "arquivo" => "file",
        "assistir" => "watch",
        "atendeu" => "answered",
        "atividade" => "activity",
        "atualizacao" => "update",
        "audio-lido" => "voice-read",
        "baixando" => "downloading",
        "canais-tardios" => "late-channels",
        "carregando" => "loading",
        "chamada" => "call",
        "chave" => "key",
        "claro" => "light",
        "cobertura" => "overlay",
        "conectando" => "connecting",
        "convite" => "invitation",
        "direta" => "direct",
        "dmconvite" => "direct-invite",
        "duplicado" => "duplicate",
        "eco" => "echo",
        "edicao" => "edit-failure",
        "enquete" => "poll",
        "entrada" => "login",
        "envio" => "send-failure",
        "erro" => "error",
        "expirou" => "timed-out",
        "falha" => "share-failure",
        "falhar" => "fail",
        "favorita" => "favorite",
        "fila-lenta" => "slow-queue",
        "fim" => "end",
        "fixadas" => "pins",
        "fone" => "headset",
        "formato" => "rich-text",
        "grupo" => "group",
        "grupoconvite" => "group-invite",
        "indefinido" => "indeterminate",
        "iniciais" => "initials",
        "iniciando" => "starting",
        "interrompida" => "interrupted",
        "leitura" => "read",
        "lento" => "slow",
        "longas" => "long",
        "marcada" => "marked",
        "mencao" => "mention",
        "mic-incerto" => "unknown-mic",
        "microfone" => "microphone",
        "midia" => "media-failure",
        "miniaturas" => "thumbnails",
        "mudancas" => "changes",
        "navegador" => "browser",
        "negada" => "denied",
        "nomes" => "names",
        "nova" => "new",
        "outra-janela" => "other-window",
        "outro" => "other",
        "paginar" => "paginate",
        "parcial" => "partial",
        "pendentes" => "pending",
        "perder" => "lose",
        "perdida" => "missed",
        "primeiro-quadro" => "first-frame",
        "procurando" => "checking",
        "publica" => "public",
        "publicar" => "publish",
        "queda" => "drop",
        "queda-rede" => "network-drop",
        "queda-total" => "disconnect",
        "recebida" => "incoming",
        "recibos" => "receipts",
        "reconectar" => "reconnect",
        "recusar" => "refuse",
        "recusou" => "declined",
        "reduzido" => "reduced",
        "registro" => "call-log",
        "reiniciando" => "restarting",
        "repetida" => "repeated",
        "restaurando" => "restoring",
        "retomar" => "resume",
        "saida" => "output",
        "salvas" => "saved",
        "sem-armazenamento" => "no-storage",
        "sem-imagem" => "no-video",
        "sem-nome" => "unnamed",
        "sem-sfu" => "no-sfu",
        "sem-transmissao" => "no-stream",
        "senha" => "password",
        "sequencia" => "consecutive",
        "servidor" => "server",
        "sessao" => "session",
        "sync-tardio" => "late-sync",
        "transmitindo" => "sharing",
        "trechos" => "snippets",
        "vazio" => "empty",
        "verificar" => "verify",
        "voltar-rede" => "network-return",
        _ => return None,
    })
}
