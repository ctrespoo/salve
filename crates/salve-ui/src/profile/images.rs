//! Two images at most. A public pair can be reused on quick reopens. The ordinary
//! avatar cache and list rendering never see the animation.
use super::*;

#[derive(Default)]
pub(crate) struct Art {
    avatar: Option<Entry>,
    banner: Option<Entry>,
    reusable: bool,
    idle_until: Option<i64>,
}

struct Entry {
    id: ProfileMediaId,
    state: State,
}

enum State {
    Loading,
    Failed,
    Ready(Arc<RenderImage>, Rc<Cell<Playback>>),
}

#[derive(Clone, Copy, Default)]
struct Playback {
    index: usize,
    waiting: bool,
}

impl Playback {
    fn advance(&mut self, count: usize) {
        self.index = (self.index + 1) % count;
        self.waiting = false;
    }

    fn play(&mut self, count: usize, active: bool, reduced: bool) -> bool {
        if !active || reduced || count <= 1 {
            self.index = 0;
            return false;
        }
        !std::mem::replace(&mut self.waiting, true)
    }
}

fn render_image(frames: Arc<Vec<ProfileFrame>>) -> Option<Arc<RenderImage>> {
    // Move the validated buffers into the renderer outside the paint callback.
    if frames.is_empty() {
        return None;
    }
    let frames = Arc::unwrap_or_clone(frames)
        .into_iter()
        .map(|f| {
            let data = image::RgbaImage::from_raw(f.width, f.height, f.bgra)?;
            Some(image::Frame::from_parts(data, 0, 0, image::Delay::from_numer_denom_ms(f.delay_ms, 1)))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Arc::new(RenderImage::new(frames)))
}

impl Art {
    fn entry(&mut self, slot: ProfileSlot) -> &mut Option<Entry> {
        match slot {
            ProfileSlot::AvatarGif => &mut self.avatar,
            ProfileSlot::Banner => &mut self.banner,
        }
    }

    fn evict(&mut self, slot: ProfileSlot, cx: &mut App) {
        let entry = self.entry(slot);
        if let Some(Entry { state: State::Ready(image, _), .. }) = entry.take() {
            cx.drop_image(image, None);
        }
    }

    fn idle(&mut self, now: i64, cx: &mut App) {
        if self.avatar.is_none() && self.banner.is_none() {
            return;
        }
        if !self.reusable || self.failed() {
            self.clear(cx);
        } else {
            self.idle_until.get_or_insert_with(|| now.saturating_add(FRESH_MS));
        }
    }

    pub(crate) fn expire(&mut self, now: i64, cx: &mut App) {
        if self.idle_until.is_some_and(|end| now >= end) {
            self.clear(cx);
        }
    }

    pub(crate) fn clear(&mut self, cx: &mut App) {
        self.idle_until = None;
        self.reusable = false;
        self.evict(ProfileSlot::AvatarGif, cx);
        self.evict(ProfileSlot::Banner, cx);
    }

    pub(crate) fn finish(
        &mut self,
        slot: ProfileSlot,
        id: &ProfileMediaId,
        frames: Option<Arc<Vec<ProfileFrame>>>,
    ) {
        if let Some(entry) = self.entry(slot)
            && entry.id == *id
            && matches!(entry.state, State::Loading)
        {
            entry.state = match frames.and_then(render_image) {
                None => State::Failed,
                Some(image) => State::Ready(image, Rc::default()),
            };
        }
    }

    pub(crate) fn banner_failed(&self) -> bool {
        self.banner.as_ref().is_some_and(|entry| matches!(entry.state, State::Failed))
    }

    pub(super) fn failed(&self) -> bool {
        [&self.avatar, &self.banner]
            .iter()
            .any(|entry| matches!(entry, Some(Entry { state: State::Failed, .. })))
    }

    // Schedule just one wake-up at the frame's deadline. A clipped or closed
    // card cannot schedule the next one. The timer holds no image data.
    fn view(entry: &Option<Entry>, id: Option<&ProfileMediaId>, radius: f32, animate: bool) -> Option<Div> {
        let Entry { id: loaded, state: State::Ready(image, playback) } = entry.as_ref()? else {
            return None;
        };
        if id != Some(loaded) {
            return None;
        }
        let image = Arc::clone(image);
        let playback = Rc::clone(playback);
        Some(
            div().size_full().child(
                canvas(
                    |bounds, w, _| {
                        let clip = bounds.intersect(&w.content_mask().bounds);
                        clip.size.width > px(0.) && clip.size.height > px(0.)
                    },
                    move |bounds, visible, w, cx| {
                        if !visible {
                            return;
                        }
                        let count = image.frame_count();
                        let mut state = playback.get();
                        let schedule = state.play(count, animate && events::active(w), cx.reduce_motion());
                        playback.set(state);
                        if schedule {
                            let delay = Duration::from(image.delay(state.index));
                            let weak = Rc::downgrade(&playback);
                            let view = w.current_view();
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(delay).await;
                                if let Some(playback) = weak.upgrade() {
                                    let mut state = playback.get();
                                    state.advance(count);
                                    playback.set(state);
                                    cx.update(|cx| cx.notify(view));
                                }
                            })
                            .detach();
                        }
                        let area = ObjectFit::Cover.get_bounds(bounds, image.size(state.index));
                        let _ = w.paint_image(bounds, area, px(radius).into(), image, state.index, false);
                    },
                )
                .size_full(),
            ),
        )
    }
}

impl Salve {
    pub(crate) fn card_style(&self) -> Option<(&ProfileStyle, bool)> {
        let Some(Dialog::Person(target, _)) = &self.dialog else { return None };
        if self.desk.ignored.iter().any(|p| p.id == target.id) {
            return None;
        }
        let Some(profile) = self.desk.profile.as_ref().filter(|p| p.person.id == target.id) else {
            return self.desk.appearances.get(&target.id).map(|(style, _)| (style, false));
        };
        if profile.ignored {
            return None;
        }
        if profile.style == ProfileStyle::default()
            && let Some(shared) = self
                .desk
                .signals
                .iter()
                .filter(|s| s.user == profile.person.id)
                .find_map(|s| s.style.as_ref())
        {
            return Some((shared, true));
        }
        Some((&profile.style, false))
    }

    pub(crate) fn sync_profile_media(&mut self, foreground: bool, cx: &mut App) {
        let source = match (&self.dialog, &self.page) {
            (Some(Dialog::Person(..)), _) => self.card_style().map(|(style, shared)| (style, !shared)),
            (None, Page::Settings(Tab::Profile)) => match &self.desk.profile_editor {
                Editor::Editing(edit) => {
                    // Text fields live in their own editor. A new bio must
                    // not evict already published, unchanged media.
                    let published = !edit.local
                        && edit.draft.banner == edit.original.banner
                        && edit.draft.avatar_gif == edit.original.avatar_gif;
                    Some((&edit.draft, published))
                }
                Editor::Initial => None,
            },
            _ => None,
        };
        let Some((style, reusable)) = source else {
            self.desk.art.idle(self.platform.now_ms(), cx);
            return;
        };
        let refs =
            [(ProfileSlot::AvatarGif, style.avatar_gif.clone()), (ProfileSlot::Banner, style.banner.clone())];
        self.desk.art.idle_until = None;
        self.desk.art.reusable = reusable;
        for (slot, id) in refs {
            if self.desk.art.entry(slot).as_ref().map(|entry| &entry.id) == id.as_ref() {
                continue;
            }
            self.desk.art.evict(slot, cx);
            let Some(id) = id.filter(|_| foreground) else {
                continue;
            };
            // Reuse a slow pending download or wait for a free slot.
            let mut active = 0;
            let mut loading = false;
            for op in self.requests.pending.borrow().values() {
                if let Pending::ProfileImage(other, key) = op {
                    active += 1;
                    loading |= *other == slot && *key == id;
                }
            }
            if loading || active < 2 {
                *self.desk.art.entry(slot) = Some(Entry { id: id.clone(), state: State::Loading });
            }
            if !loading && active < 2 {
                self.request(
                    Command::LoadProfileImage { slot, id: id.clone() },
                    Pending::ProfileImage(slot, id),
                );
            }
        }
    }

    pub(crate) fn banner_art(&self, style: &ProfileStyle, card: bool) -> Option<Div> {
        Art::view(&self.desk.art.banner, style.banner.as_ref(), 11., card && !self.reduced)
    }

    pub(crate) fn photo_art(&self, style: &ProfileStyle, size: f32, card: bool) -> Option<Div> {
        let content =
            Art::view(&self.desk.art.avatar, style.avatar_gif.as_ref(), size / 2., card && !self.reduced)?;
        Some(div().size(px(size)).flex_none().child(content))
    }

    pub(crate) fn uploaded_art(&mut self, slot: ProfileSlot, id: ProfileMediaId) {
        self.change_style(|style| match slot {
            ProfileSlot::AvatarGif => style.avatar_gif = Some(id),
            ProfileSlot::Banner => style.banner = Some(id),
        });
    }

    pub(super) fn art_controls(&self, style: &ProfileStyle, regular: bool, pending: bool) -> Div {
        let t = self.t;
        let pick =
            |slot| move |s: &mut Salve, _: &mut Window, cx: &mut Cx| s.pick(chat::Pick::Profile(slot), cx);
        let failed = self.desk.art.failed();
        col()
            .gap_2()
            .child(self.hint(t.profile_media_hint))
            .child(self.hint(t.profile_media_warning))
            .when(!regular, |d| d.child(self.hint(t.profile_gif_first)))
            .when(!pending, |d| {
                d.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .when(regular, |d| {
                            d.child(self.btn("image-plus", t.profile_gif, pick(ProfileSlot::AvatarGif)))
                        })
                        .when(style.avatar_gif.is_some(), |d| {
                            d.child(self.btn("trash-2", t.profile_remove_gif, |s, _, _| {
                                s.change_style(|v| v.avatar_gif = None)
                            }))
                        })
                        .child(self.btn("image-plus", t.profile_banner, pick(ProfileSlot::Banner)))
                        .when(style.banner.is_some(), |d| {
                            d.child(self.btn("trash-2", t.profile_remove_banner, |s, _, _| {
                                s.change_style(|v| v.banner = None)
                            }))
                        }),
                )
            })
            .when(failed, |d| {
                d.child(self.hint(t.profile_media_missing))
                    .child(self.btn("rotate-ccw", t.retry, |s, _, cx| s.desk.art.clear(cx)).self_start())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_timer_only_for_active_visible_motion() {
        let mut p = Playback::default();
        assert!(!p.play(2, true, true));
        assert!(!p.play(2, false, false));
        assert!(!p.play(1, true, false));
        assert!(p.play(2, true, false));
        assert!(!p.play(2, true, false));
        p.advance(2);
        assert_eq!(p.index, 1);
        assert!(!p.play(2, true, true));
        assert_eq!(p.index, 0);
    }

    #[test]
    fn stale_or_invalid_image_does_not_replace_current_reference() {
        let id = ProfileMediaId::new("mxc://example.org/card");
        let mut art =
            Art { banner: Some(Entry { id: id.clone(), state: State::Loading }), ..Default::default() };
        art.finish(ProfileSlot::Banner, &ProfileMediaId::new("mxc://example.org/old"), None);
        assert!(!art.failed());
        art.finish(ProfileSlot::Banner, &id, Some(Arc::new(Vec::new())));
        assert!(art.failed());
    }
}
