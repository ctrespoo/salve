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
        {
            let mut handled = false;
            for entry in item.into_entries() {
                match entry {
                    gpui_kit::ClipboardEntry::Image(image) => {
                        self.attach_image(image.format, image.bytes, cx)
                    }
                    gpui_kit::ClipboardEntry::ExternalPaths(paths) => {
                        self.drop_files(paths.paths().to_vec(), cx)
                    }
                    _ => continue,
                }
                handled = true;
            }
            if !handled {
                return;
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify()
        }
    }
    fn attach_image(&mut self, format: ImageFormat, bytes: Vec<u8>, cx: &mut App) {
        self.attach_files(
            self.chat.clone(),
            vec![Upload {
                file_name: format!("salve.{}", format.extension()).into(),
                mime: format.mime_type().into(),
                bytes: bytes.into(),
            }],
            cx,
        )
    }
}
// The editor only consumes text. Read the file before the browser invalidates the paste event data.
#[cfg(target_arch = "wasm32")]
pub(super) fn listen(w: &Window, cx: &mut Cx) {
    use wasm_bindgen::{JsCast, closure::Closure};
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let window = w.window_handle();
    let view = cx.weak_entity();
    let app = cx.to_async();
    let callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        let paste = event.type_() == "paste";
        let data = if paste {
            event.dyn_ref::<web_sys::ClipboardEvent>().and_then(|e| e.clipboard_data())
        } else {
            event.dyn_ref::<web_sys::DragEvent>().and_then(|e| e.data_transfer())
        };
        if !paste {
            event.prevent_default();
            let hovering = matches!(event.type_().as_str(), "dragover" | "dragenter");
            app.update(|cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.chat_visible() {
                        let old = s.desk.drag_until;
                        s.desk.drag_until = if hovering { s.platform.now_ms() + 450 } else { 0 };
                        if (old == 0) == hovering {
                            cx.notify()
                        }
                    }
                });
            });
            if hovering || event.type_() == "dragleave" {
                return;
            }
        }
        let Some(files) = data.and_then(|d| d.files()).filter(|v| v.length() > 0) else { return };
        let target = app.update(|cx| {
            window
                .update(cx, |_, w, cx| {
                    let v = view.upgrade()?;
                    let s = v.read(cx);
                    if (paste && s.paste_target(w, cx))
                        || (!paste && s.chat_visible() && s.current().is_some_and(|r| r.permissions.send))
                    {
                        Some((s.chat.clone()?, s.desk.session()))
                    } else {
                        None
                    }
                })
                .ok()
                .flatten()
        });
        let Some((room, session)) = target else { return };
        event.prevent_default();
        event.stop_immediate_propagation();
        // FileList is cleared when the event handler returns. Keep only the
        // handles and validate the entire selection before reading any data.
        let mut budget = AttachmentBudget::new(PlatformKind::Web);
        let selected = if files.length() as usize > AttachmentBudget::MAX_FILES {
            Err(budget.exceeded())
        } else {
            (0..files.length())
                .map(|i| {
                    let file = files.get(i).ok_or(FailureKind::Storage)?;
                    budget.include(file.size() as u64)?;
                    Ok(file)
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let app = app.clone();
        let view = view.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let result = async {
                let files = selected?;
                let mut uploads = Vec::with_capacity(files.len());
                for file in files {
                    if session.strong_count() == 0 {
                        return Err(FailureKind::Storage);
                    }
                    let data = wasm_bindgen_futures::JsFuture::from(file.array_buffer())
                        .await
                        .map_err(|_| FailureKind::Storage)?;
                    uploads.push(Upload {
                        file_name: file.name().into(),
                        mime: file.type_().into(),
                        bytes: js_sys::Uint8Array::new(&data).to_vec().into(),
                    });
                }
                Ok(uploads)
            }
            .await;
            if session.strong_count() == 0 {
                return;
            }
            app.update(|cx| {
                let _ = view.update(cx, |s, cx| {
                    if s.room(&room).is_some() {
                        match result {
                            Ok(uploads) => s.attach_files(Some(room), uploads, cx),
                            Err(error) => s.error = Some(error),
                        }
                        cx.notify()
                    }
                });
            })
        });
    });
    let events = ["paste", "dragenter", "dragleave", "dragover", "drop"];
    for name in events {
        let _ = doc.add_event_listener_with_callback_and_bool(name, callback.as_ref().unchecked_ref(), true);
    }
    cx.on_release(move |_, _| {
        for name in events {
            let _ = doc.remove_event_listener_with_callback_and_bool(
                name,
                callback.as_ref().unchecked_ref(),
                true,
            );
        }
    })
    .detach();
}
