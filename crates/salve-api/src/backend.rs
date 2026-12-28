use crate::{Command, Event, RequestId, VideoOutput};
use futures_channel::mpsc::UnboundedReceiver;
use std::rc::Rc;

/// Nonblocking services called from the UI thread.
pub trait Backend {
    /// Each request receives exactly one [`Event::Finished`] with the original ID.
    fn send(&self, request: RequestId, command: Command);

    fn video(&self) -> Rc<dyn VideoOutput>;
}

/// Services and their single-consumer event stream.
pub struct Connected {
    pub backend: Rc<dyn Backend>,
    pub events: UnboundedReceiver<Event>,
}
