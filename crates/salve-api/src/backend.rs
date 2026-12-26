use crate::{Command, Event, RequestId, VideoOutput};
use futures_channel::mpsc::UnboundedReceiver;
use std::rc::Rc;

/// Serviços vistos pela interface. Chamado sempre na thread da interface e nunca a bloqueia.
pub trait Backend {
    /// Todo pedido recebe exatamente um [`Event::Finished`] com o mesmo ID.
    fn send(&self, request: RequestId, command: Command);

    fn video(&self) -> Rc<dyn VideoOutput>;
}

/// Serviços prontos e a fila de eventos, que tem um único leitor.
pub struct Connected {
    pub backend: Rc<dyn Backend>,
    pub events: UnboundedReceiver<Event>,
}
