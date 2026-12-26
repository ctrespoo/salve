use super::*;
impl Salve {
    fn paste_target(&self, w: &Window, cx: &App) -> bool {
        self.chat_visible()
            && self.recorder.is_none()
            && self.current().is_some_and(|r| r.permissions.send)
            && !matches!(self.compose, Compose::Edit(..))
            && self.composer.focus_handle(cx).is_focused(w)
    }
    pub(super) fn paste_image(&mut self, _: &gpui_kit::component::input::Paste, w: &mut Window, cx: &mut Cx) {
        if !cfg!(target_arch = "wasm32")
            && self.paste_target(w, cx)
            && let Some(item) = cx.read_from_clipboard()
            && let Some(gpui_kit::ClipboardEntry::Image(image)) =
                item.into_entries().find(|i| matches!(i, gpui_kit::ClipboardEntry::Image(_)))
        {
            self.attach_image(image.format, image.bytes, cx);
            cx.stop_propagation();
            w.prevent_default();
            cx.notify()
        }
    }
    fn attach_image(&mut self, format: ImageFormat, bytes: Vec<u8>, cx: &mut App) {
        self.set_attachment(
            Some(Upload {
                file_name: format!("salve.{}", format.extension()).into(),
                mime: format.mime_type().into(),
                bytes: bytes.into(),
            }),
            cx,
        )
    }
}
// O componente de edição consome apenas texto. Obtenha o arquivo antes que
// o navegador invalide o conteúdo do evento de colagem.
#[cfg(target_arch = "wasm32")]
pub(super) fn listen(w: &Window, cx: &mut Cx) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let window = w.window_handle();
    let view = cx.weak_entity();
    let app = cx.to_async();
    let callback =
        Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(move |event: web_sys::ClipboardEvent| {
            let Some(files) = event.clipboard_data().and_then(|c| c.files()) else { return };
            let Some((file, format)) = (0..files.length()).find_map(|i| {
                let file = files.get(i)?;
                let fmt = ImageFormat::from_mime_type(&file.type_())?;
                Some((file, fmt))
            }) else {
                return;
            };
            let target = app.update(|cx| {
                window
                    .update(cx, |_, w, cx| {
                        let v = view.upgrade()?;
                        let s = v.read(cx);
                        if s.paste_target(w, cx) { s.chat.clone() } else { None }
                    })
                    .ok()
                    .flatten()
            });
            let Some(room) = target else { return };
            event.prevent_default();
            event.stop_immediate_propagation();
            let app = app.clone();
            let view = view.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let result = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await;
                app.update(|cx| {
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = view.update(cx, |s, cx| {
                            if s.chat.as_ref() == Some(&room) && s.paste_target(w, cx) {
                                match result {
                                    Ok(data) => {
                                        s.attach_image(format, js_sys::Uint8Array::new(&data).to_vec(), cx)
                                    }
                                    Err(_) => s.error = Some(FailureKind::Unexpected),
                                }
                                cx.notify()
                            }
                        });
                    });
                })
            });
        });
    if doc.add_event_listener_with_callback_and_bool("paste", callback.as_ref().unchecked_ref(), true).is_ok()
    {
        cx.on_release(move |_, _| {
            let _ = doc.remove_event_listener_with_callback_and_bool(
                "paste",
                callback.as_ref().unchecked_ref(),
                true,
            );
        })
        .detach()
    }
}
