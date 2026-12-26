use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};

macro_rules! text_id {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Arc<str>);

        impl $name {
            pub fn new(value: impl Into<Arc<str>>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

text_id!(
    /// Pessoa, no formato `@nome:servidor`.
    UserId,
    /// Sala Matrix. Comunidades (Spaces) também são salas.
    RoomId,
    /// Aparelho conectado à conta.
    DeviceId,
    /// Item da linha do tempo. Continua o mesmo entre o envio local e a confirmação.
    MessageId,
    /// Mensagem já aceita pelo servidor. Vale em qualquer aparelho e em links.
    EventId,
    /// Mídia que o núcleo sabe baixar e, se preciso, decifrar. Opaco para a interface.
    MediaId,
    /// Vídeo de câmera ou de tela em uma chamada.
    TrackId,
    /// Tela ou janela oferecida para transmissão.
    ShareSourceId,
    /// Microfone, saída de som ou câmera.
    MediaDeviceId,
    /// Verificação de aparelho em andamento.
    VerificationId,
);

/// Liga um pedido à sua resposta em [`crate::Event::Finished`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(pub u64);
