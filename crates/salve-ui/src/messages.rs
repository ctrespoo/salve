use super::*;
use chat::duration;

/// The editor never converts an attachment into a new text message.
/// An empty caption is an invitation to add one to an existing upload.
pub(super) fn editable_text(m: &Message) -> Option<&str> {
    if !m.mine || !m.can_edit || m.change.is_some() {
        return None;
    }
    match &m.body {
        Body::Text(text) | Body::Spoiler { source: text, .. } => Some(text),
        Body::Image(v) | Body::Video(v) | Body::File(v) if m.event.is_some() => {
            Some(v.spoiler_source.as_deref().or(v.caption.as_deref()).unwrap_or_default())
        }
        _ => None,
    }
}

pub(super) fn edit_label(m: &Message, t: &Texts) -> &'static str {
    match &m.body {
        Body::Image(v) | Body::Video(v) | Body::File(v) if v.caption.is_some() => t.edit_caption,
        Body::Image(_) | Body::Video(_) | Body::File(_) => t.add_caption,
        _ => t.edit,
    }
}

fn allowed(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    if rest.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" | "http" => rest.strip_prefix("//").is_some_and(|s| !s.is_empty() && !s.starts_with('/')),
        "matrix" => true,
        _ => false,
    }
}
/// Wraps bare addresses in angle brackets, which makes `matrix:` ones clickable.
/// Code and raw HTML stay exactly as written.
fn markdown(text: &str) -> String {
    use ::markdown::mdast::Node;
    let mut result = String::with_capacity(text.len());
    let mut done = 0;
    // Most messages have no address and need no second parse. The parser panics
    // on some inputs (wooorm/markdown-rs#275), which must not take the app down.
    if text.contains(':')
        && let Ok(Ok(tree)) =
            std::panic::catch_unwind(|| ::markdown::to_mdast(text, &::markdown::ParseOptions::gfm()))
    {
        let mut nodes = vec![&tree];
        while let Some(node) = nodes.pop() {
            match (node, node.position()) {
                (Node::Code(_) | Node::InlineCode(_) | Node::Html(_), Some(at)) => {
                    link_text(&text[done..at.start.offset], &mut result);
                    done = at.end.offset;
                    result.push_str(&text[at.start.offset..done]);
                }
                _ => nodes.extend(node.children().into_iter().flatten().rev()),
            }
        }
    }
    link_text(&text[done..], &mut result);
    result
}
fn link_text(text: &str, result: &mut String) {
    for token in text.split_inclusive(char::is_whitespace) {
        let url = trim_url(token);
        if allowed(url) && !url.contains(['<', '>']) {
            result.push('<');
            result.push_str(url);
            result.push('>');
            result.push_str(&token[url.len()..])
        } else {
            result.push_str(token)
        }
    }
}
/// Drops the punctuation and Markdown markers that follow an address in a
/// sentence. A closing bracket stays when the address also opens it.
fn trim_url(token: &str) -> &str {
    let unmatched =
        |open: char, close: char| token.matches(close).count().saturating_sub(token.matches(open).count());
    let mut round = unmatched('(', ')');
    let mut square = unmatched('[', ']');
    token.trim_end_matches(|c: char| {
        let extra = match c {
            ')' => &mut round,
            ']' => &mut square,
            _ => return c.is_whitespace() || ".,;!?>\"'`*~".contains(c),
        };
        if *extra == 0 {
            return false;
        }
        *extra -= 1;
        true
    })
}
/// The addresses that the message menu can open or copy.
fn addresses(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .map(|s| trim_url(s.split_once("](").map_or(s, |(_, v)| v).trim_start_matches('<')))
        .filter(|v| allowed(v))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Direct,
    Group,
    Channel,
}

impl Layout {
    pub(super) fn for_room(kind: &RoomKind) -> Self {
        match kind {
            RoomKind::Direct { .. } | RoomKind::Notes { isolated: true } => Self::Direct,
            RoomKind::Group | RoomKind::Notes { isolated: false } => Self::Group,
            RoomKind::Text | RoomKind::Announcements | RoomKind::Voice => Self::Channel,
        }
    }

    pub(super) fn bubbles(self) -> bool {
        matches!(self, Self::Direct | Self::Group)
    }
}

fn setup(item: &TimelineItem) -> bool {
    matches!(item, TimelineItem::Notice {notice,..} if !matches!(notice,Notice::Call(_)))
}
pub(super) fn locked(item: &TimelineItem) -> bool {
    matches!(item,TimelineItem::Message(m) if m.body==Body::Undecryptable)
}
/// Remove only the initial creation, mutual invite and first joins from a direct
/// chat. Later joins, third parties, security changes and calls stay visible.
pub(super) fn direct_history(mut t: Arc<Timeline>, me: &UserId, peer: &UserId) -> Arc<Timeline> {
    let first =
        t.items.iter().find(|item| !matches!(item, TimelineItem::Day { .. } | TimelineItem::NewMessages));
    if !matches!(first, Some(TimelineItem::Notice { who, notice: Notice::Created, .. })
        if &who.id == me || &who.id == peer)
    {
        return t;
    }
    let mut joined = [false; 2];
    let mut invited = false;
    let mut initial = true;
    let mut items = Vec::with_capacity(t.items.len());
    let mut day = None;
    for item in t.items.iter() {
        match item {
            TimelineItem::Day { .. } => {
                day = Some(item);
                continue;
            }
            TimelineItem::Notice { who, notice, .. } if initial => {
                let role = if &who.id == me {
                    Some(0)
                } else if &who.id == peer {
                    Some(1)
                } else {
                    None
                };
                if let Some(actor) = role {
                    match notice {
                        Notice::Created => continue,
                        Notice::Invited(person) if !invited && (&person.id == me || &person.id == peer) => {
                            invited = true;
                            continue;
                        }
                        Notice::Joined if !joined[actor] => {
                            joined[actor] = true;
                            initial = joined != [true; 2];
                            continue;
                        }
                        Notice::EncryptionEnabled | Notice::Call(_) => {}
                        _ => initial = false,
                    }
                } else {
                    initial = false;
                }
            }
            _ => {}
        }
        if let Some(header) = day.take() {
            items.push(header.clone());
        }
        items.push(item.clone());
    }
    Arc::make_mut(&mut t).items = items.into();
    t
}

/// Reconcile result snapshots with confirmed changes from the live timeline.
/// Run after either input arrives, including a search that finished after a redaction.
pub(super) fn sync_results(results: &mut [FoundMessage], items: &[TimelineItem]) {
    if results.is_empty() {
        return;
    }
    for (event, body) in confirmed_changes(items) {
        if let Some(result) = results.iter_mut().find(|r| r.event == *event) {
            update_result(result, body);
        }
    }
}

pub(super) fn confirmed_changes(items: &[TimelineItem]) -> impl Iterator<Item = (&EventId, &Body)> {
    items.iter().filter_map(|item| {
        let TimelineItem::Message(m) = item else { return None };
        if m.body != Body::Deleted && (!m.edited || m.change.is_some()) {
            return None;
        }
        Some((m.event.as_ref()?, &m.body))
    })
}

/// Search and bookmarks use the visible caption. The gallery needs the
/// original media type to open the correct viewer, even after a caption edit.
pub(super) fn update_result(row: &mut FoundMessage, body: &Body) -> bool {
    if row.content == PreviewContent::Deleted {
        return false;
    }
    let (content, attachment) = match body {
        Body::Deleted => (PreviewContent::Deleted, None),
        Body::Text(s) | Body::Spoiler { preview: s, .. } => (PreviewContent::Text(s.clone()), None),
        Body::Image(v) => (PreviewContent::Image, Some(v)),
        Body::Video(v) => (PreviewContent::Video, Some(v)),
        Body::File(v) => (PreviewContent::File(v.file_name.clone()), Some(v)),
        _ => return false,
    };
    let content = if row.attachment.is_some() {
        if row.attachment.as_deref() != attachment {
            row.attachment = attachment.map(|v| Arc::new(v.clone()));
        }
        content
    } else if let Some(caption) = attachment.and_then(|v| v.caption.as_ref()) {
        PreviewContent::Text(caption.clone())
    } else {
        content
    };
    if row.content == content {
        return false;
    }
    row.content = content;
    true
}

pub(super) fn project(t: Arc<Timeline>) -> Arc<Timeline> {
    let last_message = t.items.iter().rposition(|v| matches!(v, TimelineItem::Message(_)));
    let trailing_marker = |i, v: &TimelineItem| {
        matches!(v, TimelineItem::NewMessages) && last_message.is_none_or(|last| i > last)
    };
    if !t.items.iter().enumerate().any(|(i, v)| locked(v) || setup(v) || trailing_marker(i, v)) {
        return t;
    }
    let mut items = Vec::new();
    for (i, item) in t.items.iter().enumerate() {
        if trailing_marker(i, item) {
            continue;
        }
        if let Some(prev) = items.last_mut()
            && ((locked(prev) && locked(item)) || (setup(prev) && setup(item)))
        {
            *prev = item.clone()
        } else {
            items.push(item.clone())
        }
    }
    Arc::new(Timeline {
        focus: t.focus.clone(),
        newer: t.newer.clone(),
        items: items.into(),
        room: t.room.clone(),
        history: t.history.clone(),
    })
}
pub(super) fn sent(m: &Message) -> bool {
    m.body != Body::Deleted
        && m.event.is_some()
        && m.change.is_none()
        && matches!(m.delivery, Delivery::Sent | Delivery::Delivered | Delivery::Read { .. })
}
pub(super) fn same_message(a: &Message, b: &Message) -> bool {
    match (&a.event, &b.event) {
        (Some(x), Some(y)) => x == y,
        _ => a.id == b.id,
    }
}
pub(super) fn readers<'a>(
    items: &'a [TimelineItem],
    target: &'a Message,
) -> impl Iterator<Item = &'a ReadReceipt> {
    let start =
        items.iter().position(|item| matches!(item,TimelineItem::Message(m) if same_message(m,target)));
    let mut seen = HashSet::new();
    let first = if start.is_none() { target.read_by.as_ref() } else { &[] };
    first
        .iter()
        .chain(
            items[start.unwrap_or(items.len())..]
                .iter()
                .filter_map(|item| match item {
                    TimelineItem::Message(m) => Some(m.read_by.iter()),
                    _ => None,
                })
                .flatten(),
        )
        .filter(move |v| v.person.id != target.sender.id && seen.insert(&v.person.id))
}
impl Pending {
    pub(super) fn outgoing(&self, room: &RoomId) -> bool {
        match self {
            Self::Voice(id, ..) => id == room,
            Self::Post(id, d) => id == room && !matches!(d.mode, Compose::Edit(..)),
            _ => false,
        }
    }
    fn matches_echo(&self, m: &Message) -> bool {
        if matches!(m.thread, Some(ThreadRelation::Reply { .. })) {
            return false;
        }
        match (self, &m.body) {
            (Self::Voice(..), Body::Voice { .. }) => true,
            (Self::Post(_, d), Body::Text(text) | Body::Spoiler { source: text, .. }) => {
                let (line, emote) = match shortcuts::outgoing(d.text.trim()) {
                    shortcuts::Line::Action(s) => (s, true),
                    shortcuts::Line::Text(s) => (s, false),
                };
                d.file.is_none() && m.emote == emote && (line == text.as_ref() || m.event.is_none())
            }
            (Self::Post(_, d), Body::File(v) | Body::Image(v) | Body::Video(v)) => {
                d.file.as_ref().is_some_and(|file| file.file_name == v.file_name)
            }
            _ => false,
        }
    }
}

impl Requests {
    // The local echo precedes Finished. Remove only its preview and keep the request data until
    // confirmation, including identical consecutive sends.
    pub(super) fn reconcile(&mut self, previous: Option<&Timeline>, next: &Timeline) {
        let pending = self.pending.get_mut();
        if next.focus.is_some() || !pending.values().any(|op| op.outgoing(&next.room)) {
            return;
        }
        let last = previous.filter(|t| t.room == next.room && t.focus.is_none()).and_then(|t| {
            t.items.iter().rev().find_map(|v| match v {
                TimelineItem::Message(m) => Some(m),
                _ => None,
            })
        });
        let start = last
            .and_then(|last| {
                next.items.iter().rposition(|v| matches!(v,TimelineItem::Message(m) if same_message(last,m)))
            })
            .map(|i| i + 1);
        for item in &next.items[start.unwrap_or(0)..] {
            let TimelineItem::Message(m) = item else { continue };
            if !m.mine || (start.is_none() && m.event.is_some() && previous.is_none_or(|t| t.focus.is_some()))
            {
                continue;
            }
            if let Some(id) = pending
                .iter()
                .filter(|(id, op)| !self.echoed.contains(id) && op.outgoing(&next.room) && op.matches_echo(m))
                .map(|(&id, _)| id)
                .min_by_key(|id| id.0)
            {
                self.echoed.insert(id);
            }
        }
    }
}

fn consecutive(previous: &TimelineItem, current: &Message) -> bool {
    let TimelineItem::Message(before) = previous else {
        return false;
    };
    before.sender.id == current.sender.id
        && before.thread == current.thread
        && !matches!(before.delivery, Delivery::Failed(_))
        && !matches!(current.delivery, Delivery::Failed(_))
        && (0..300_000).contains(&current.timestamp_ms.saturating_sub(before.timestamp_ms))
}

/// Whether a message being sent now goes under `previous`'s header, as its echo will in `consecutive`.
pub(super) fn continues_header(previous: &TimelineItem, now: i64) -> bool {
    matches!(previous, TimelineItem::Message(m) if m.mine
        && m.thread.is_none()
        && !matches!(m.delivery, Delivery::Failed(_))
        && (0..300_000).contains(&now.saturating_sub(m.timestamp_ms)))
}

impl Salve {
    fn activity(&self, id: &MessageId) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(raw) = &self.raw_history else { return div() };
        let Some(end) = raw.items.iter().position(|i| matches!(i,TimelineItem::Notice{id:k,..} if k==id))
        else {
            return div();
        };
        let start = raw.items[..end].iter().rposition(|v| !setup(v)).map_or(0, |i| i + 1);
        let mut lines = Vec::new();
        let mut created = None;
        let mut renamed = None;
        let mut unique = Vec::new();
        let mut seen = HashSet::new();
        let mut joined = true;
        let mut arrivals = Vec::new();
        let mut left = true;
        for v in &raw.items[start..=end] {
            let TimelineItem::Notice { who, notice, timestamp_ms, .. } = v else { continue };
            if seen.insert(&who.id) {
                unique.push(who);
                if matches!(notice, Notice::Joined) {
                    arrivals.push(who)
                }
            }
            match notice {
                Notice::Created => created = Some(who),
                Notice::RoomRenamed { new, .. } => renamed = Some((who, new)),
                _ => {}
            }
            joined &= matches!(notice, Notice::Joined);
            left &= matches!(notice, Notice::Left);
            let (template, extra) = match notice {
                Notice::Created => (t.created, ""),
                Notice::Joined => (t.joined, ""),
                Notice::Left => (t.left, ""),
                Notice::Invited(v) => (t.did_invite, v.name.as_ref()),
                Notice::Removed(v) => (t.removed, v.name.as_ref()),
                Notice::Banned(v) => (t.did_ban, v.name.as_ref()),
                Notice::Unbanned(v) => (t.unbanned, v.name.as_ref()),
                Notice::InviteDeclined => (t.declined_invite, ""),
                Notice::RoomRenamed { new, .. } => (t.renamed, new.as_ref()),
                Notice::TopicChanged(n) => (t.changed, n.as_ref()),
                Notice::EncryptionEnabled => (t.secured, ""),
                Notice::Call(_) => continue,
                Notice::NameChanged { new: Some(new), .. } => (t.rename_detail, new.as_ref()),
                Notice::NameChanged { new: None, .. } => (t.removed_name, ""),
                Notice::AvatarChanged => (t.changed_picture, ""),
                Notice::RoomAvatarChanged => (t.changed_avatar, ""),
                Notice::SettingsChanged => (t.changed_settings, ""),
                Notice::PinsChanged => (t.changed_pins, ""),
            };
            lines.push((
                who,
                self.time(*timestamp_ms),
                format!("{} {extra}", template.replace("{}", &who.name)),
            ));
        }
        let detail = |i: usize, (who, time, text): (&Person, String, String)| {
            let start = text.find(who.name.as_ref());
            row()
                .w_full()
                .gap_3()
                .py_1()
                .px_3()
                .child(self.person_button(who, format!("notice-{id}-{i}")).child(self.face(who, 28.)))
                .child(div().flex_1().text_size(px(14.)).text_color(rgb(p.sub)).child(
                    gpui_kit::StyledText::new(text).with_highlights(start.map(|start| {
                        (
                            start..start + who.name.len(),
                            gpui_kit::HighlightStyle { color: Some(rgb(p.fg).into()), ..Default::default() },
                        )
                    })),
                ))
                .child(label(time, 12., p.sub).w(px(if self.lang.twelve_hour() { 62. } else { 39. })))
        };
        if lines.len() == 1 {
            return detail(0, lines.remove(0));
        }
        let membership = |people: &[&Person], entering: bool| {
            let mut names = people[0].name.to_string();
            if let Some(other) = people.get(1) {
                names.push_str(if people.len() == 2 { t.and_names } else { ", " });
                names.push_str(&other.name);
            }
            if people.len() > 2 {
                names.push(' ');
                names.push_str(&t.more_people.replace("{}", &(people.len() - 2).to_string()));
            }
            match (entering, people.len() == 1) {
                (true, true) => t.joined,
                (false, true) => t.left,
                (true, false) => t.joined_many,
                (false, false) => t.left_many,
            }
            .replace("{}", &names)
        };
        let summary = if joined || left {
            membership(&unique, joined)
        } else if let Some(creator) = created {
            let mut text = if let Some((who, name)) = renamed
                && creator.id == who.id
            {
                t.created_named.replace("{name}", name).replacen("{}", &creator.name, 1)
            } else {
                t.created.replace("{}", &creator.name)
            };
            if !arrivals.is_empty() {
                text.push_str(" · ");
                text.push_str(&membership(&arrivals, true))
            }
            text
        } else {
            // Show a real event in the preview, omitting room setup events.
            let first = lines[0].2.trim_end();
            let last = lines.last().map_or(first, |line| line.2.trim_end());
            if first == last || first.chars().count() + last.chars().count() > 82 {
                first.to_owned()
            } else {
                format!("{first} · {last}")
            }
        };
        // The summary takes the newest notice's id, so any earlier one keeps it open.
        let run: Vec<_> = raw.items[start..=end]
            .iter()
            .filter_map(|v| match v {
                TimelineItem::Notice { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let open = run.iter().any(|id| self.desk.expanded.contains(id));
        let key = id.clone();
        col()
            .w_full()
            .max_w(px(580.))
            .items_center()
            .rounded(px(14.))
            .when(open, |d| d.bg(rgb(p.panel)).pb_2())
            .child(
                self.hit(format!("activity-{id}"), summary.clone(), move |s, _, _| {
                    let mut was_open = false;
                    for id in &run {
                        was_open |= s.desk.expanded.remove(id);
                    }
                    if !was_open {
                        s.desk.expanded.insert(key.clone());
                    }
                    let offset = s.history.logical_scroll_top();
                    let bottom = offset.item_ix == s.history.item_count();
                    s.history.reset(s.history.item_count());
                    if bottom { s.history.scroll_to_end() } else { s.history.scroll_to(offset) }
                })
                .gap_2()
                .px_3()
                .py_2()
                .max_w_full()
                .child(
                    row()
                        .flex_none()
                        .pl_1()
                        .children(unique.iter().take(3).map(|who| self.face(who, 24.).ml(px(-5.)))),
                )
                .child(label(summary, 14., p.sub).min_w_0())
                .child(icon(if open { "chevron-up" } else { "chevron-down" }, 16., p.sub)),
            )
            .when(open, |d| {
                d.child(self.rule()).children(lines.into_iter().enumerate().map(|(i, line)| detail(i, line)))
            })
    }
    pub(super) fn unlock(&self) -> Div {
        let t = self.t;
        let p = self.p;
        col()
            .max_w(px(510.))
            .rounded(px(20.))
            .bg(rgb(p.panel))
            .p_5()
            .gap_3()
            .child(icon("lock-keyhole", 26., p.accent))
            .child(self.title(t.old_messages, 20.))
            .child(self.hint(t.unlock_help))
            .child(self.primary(
                "shield-check",
                t.verify_elsewhere,
                send(Command::StartVerification { with: VerificationTarget::OwnDevices }),
            ))
            .child(self.btn("key-round", t.use_key, show(Dialog::Recover)))
    }
    fn resize_spoiler(&self) {
        self.history.remeasure();
        if let Some(view) = &self.desk.discussion {
            view.remeasure();
        }
    }

    pub(super) fn hide_spoiler(&mut self) {
        if self.desk.revealed.take().is_some() {
            self.resize_spoiler();
        }
    }

    fn text_body(&self, text: &str, m: &Message, small: bool) -> Div {
        let p = self.p;
        let size = (if small { 14. } else { 16. }) * f32::from(self.scale) / 100.;
        let weak = self.weak.clone();
        div()
            .min_w_0()
            .max_w_full()
            .text_color(rgb(p.fg))
            .text_size(px(size))
            .line_height(px(size * 1.35))
            .child(
                gpui_kit::component::text::TextView::markdown(
                    format!("text-{}", m.event.as_ref().map_or(m.id.as_str(), EventId::as_str)),
                    markdown(&picker::display_faces(text, self.lang)),
                )
                .style(
                    gpui_kit::component::text::TextViewStyle::default()
                        .table(gpui_kit::StyleRefinement::default().bg(rgb(p.side)).border_color(rgb(p.line)))
                        .code_block(
                            gpui_kit::StyleRefinement::default()
                                .bg(rgb(p.side))
                                .border_color(rgb(p.line))
                                .text_color(rgb(p.fg)),
                        ),
                )
                .selectable(true)
                .scrollable(false)
                .image_source(|_| gpui_kit::ImageSource::from("icons/image.svg"))
                .link(|link, _| allowed(&link.url).then(|| link.clone()))
                .on_link_click(move |url, _, w, cx| {
                    cx.stop_propagation();

                    let _ = weak.update(cx, |s, cx| {
                        if allowed(url) && !s.visit_link(url, w, cx) {
                            s.platform.open_url(url)
                        }
                        cx.notify()
                    });
                }),
            )
    }

    fn spoiler_view(&self, m: &Message, preview: &str, source: &Arc<str>, small: bool) -> Div {
        let p = self.p;
        let size = (if small { 14. } else { 16. }) * f32::from(self.scale) / 100.;

        let shown =
            self.desk.revealed.as_ref().is_some_and(|(id, saved)| {
                *id == m.id && saved.upgrade().as_deref() == Some(source.as_ref())
            });
        let id = m.id.clone();
        let saved = Arc::downgrade(source);
        let (symbol, action) =
            if shown { ("eye-off", self.t.hide_spoiler) } else { ("eye", self.t.show_spoiler) };
        let content = if shown {
            self.text_body(&spoiler::display(source, true), m, small)
        } else {
            // A hidden part must never create a clickable link or
            // trigger a preview. Render the fallback as literal text.
            label(picker::display_faces(preview, self.lang).into_owned(), size, p.fg)
                .min_w_0()
                .whitespace_normal()
        };
        col().gap_2().min_w_0().max_w_full().child(content).child(
            self.btn(symbol, action, move |s, _, _| {
                s.desk.revealed = if shown { None } else { Some((id.clone(), saved.clone())) };
                s.resize_spoiler();
            })
            .id(format!("spoiler-{}", m.id))
            .self_start(),
        )
    }

    pub(super) fn message_body(&self, m: &Message, index: usize, small: bool) -> Div {
        if m.emote {
            let content = match &m.body {
                Body::Text(text) => Some(self.text_body(text, m, small)),
                Body::Spoiler { preview, source } => Some(self.spoiler_view(m, preview, source, small)),
                _ => None,
            };
            if let Some(content) = content {
                return col()
                    .min_w_0()
                    .max_w_full()
                    .gap_1()
                    .border_l_2()
                    .border_color(rgb(self.p.accent))
                    .pl_2()
                    .child(bold(format!("✦ {}", m.sender.name), 13., self.p.accent).truncate())
                    .child(content.italic());
            }
        }
        if let Body::Text(text) = &m.body
            && let Some(id) = links::contact_card(text)
        {
            return self.contact_message(&id, m, small);
        }
        match &m.body {
            Body::Text(text) => self.text_body(text, m, small),
            Body::Spoiler { preview, source } => self.spoiler_view(m, preview, source, small),
            Body::Image(v)
            | Body::Sticker(v)
            | Body::Video(v)
            | Body::Voice { media: v, .. }
            | Body::File(v) => self.media_view(v, m, small, index),
            Body::Location(place) => self.place_card(m, place, small),
            Body::Poll(poll) => self.poll_card(m, poll, small),
            Body::Deleted | Body::Unsupported | Body::Undecryptable => self.hint(self.summary(m)),
        }
    }

    pub(super) fn item(&self, index: usize, side: bool, layout: Layout) -> Div {
        let bubbles = layout.bubbles();
        let Some(tl) = &self.timeline else { return div() };
        let p = self.p;
        let t = self.t;
        let inset = if side || self.small() { 18. } else { 44. };
        let mut item = col().w_full().px(px(inset)).py(px(if bubbles { 6. } else { 11. }));
        if index == 0 {
            let action = send(Command::LoadOlder(tl.room.clone()));
            return item.items_center().child(match &tl.history {
                History::Idle => div(),
                History::Loading => self.hint(t.loading),
                History::Failed(f) => col().child(self.hint(self.failure(f.kind))).child(self.btn(
                    "refresh-cw",
                    t.retry,
                    action,
                )),
                History::Complete => self.current().map_or_else(div, |r| self.beginning(r)),
            });
        }
        let Some(entry) = tl.items.get(index - 1) else { return div() };
        if locked(entry) {
            if self.last_locked == Some(index - 1) {
                return item.items_center().child(self.unlock());
            }
            return item.child(self.hint(t.hidden_history));
        }
        match entry {
            TimelineItem::Day { timestamp_ms } => item.child(self.divider(&self.day(*timestamp_ms), p.sub)),
            TimelineItem::NewMessages => item.child(self.divider(t.new_messages, p.accent)),
            TimelineItem::Notice { notice: Notice::Call(outcome), who, timestamp_ms, .. } => {
                let own = self.account().is_some_and(|me| me.user_id == who.id);
                let (ic, title, c) = match outcome {
                    CallOutcome::Started => ("phone", t.called, p.fg),
                    CallOutcome::Missed => {
                        ("phone-off", if own { t.unanswered_call } else { t.missed }, p.bad)
                    }
                    CallOutcome::Declined => ("phone-off", t.declined_call, p.bad),
                };
                item.items_center().child(
                    row()
                        .py_2()
                        .px_3()
                        .gap_2()
                        .rounded(px(14.))
                        .bg(rgb(p.panel))
                        .child(icon(ic, 18., c))
                        .child(
                            col()
                                .child(bold(title, 14., c))
                                .when(!own, |d| d.child(label(who.name.to_string(), 12., p.sub).truncate())),
                        )
                        .child(label(self.time(*timestamp_ms), 12., p.sub)),
                )
            }
            TimelineItem::Notice { id, .. } => item.items_center().child(self.activity(id)),
            TimelineItem::Message(m) => {
                let small = side || self.width < 1030. || self.desk.pane.is_some() && self.width < 1430.;
                if m.mentions_me
                    || matches!(&self.desk.jump,Some(Jump::Shown(id,_)) if m.event.as_ref()==Some(id))
                {
                    item = item.bg(rgb(p.tint)).border_l_2().border_color(rgb(p.accent))
                }
                if m.pinned && m.body != Body::Deleted {
                    item = item.child(row().gap_2().child(icon("pin", 13., p.accent)).child(label(
                        t.pinned_message,
                        12.,
                        p.accent,
                    )))
                }
                let mut inner = col().gap_1();
                if index == tl.items.len() && !self.has_outgoing(&tl.room) {
                    item = item.pb(px(if side { 34. } else { 38. }))
                }
                let color = author_color(p, m.sender.id.as_str());
                let scale = f32::from(self.scale) / 100.;
                let change = self.change(m);
                let compact_status = change.is_none()
                    && m.event.is_some()
                    && matches!(m.delivery, Delivery::Read { .. } | Delivery::Delivered | Delivery::Sent);
                let standalone_sticker =
                    bubbles && matches!(m.body, Body::Sticker(_)) && m.reply_to.is_none();
                let overlay = bubbles
                    && matches!(&m.body, Body::Image(media)|Body::Video(media) if media.caption.is_none() && self.media.pictures.contains_key(media.thumbnail.as_ref().unwrap_or(&media.id)))
                    && (!m.mine || compact_status);
                let grouped = index > 1 && consecutive(&tl.items[index - 2], m);
                let followed = matches!(tl.items.get(index),Some(TimelineItem::Message(next)) if consecutive(entry,next));
                if grouped {
                    item = item.pt_0();
                }
                let saved = m
                    .event
                    .as_ref()
                    .is_some_and(|event| self.current().is_some_and(|room| room.bookmarks.contains(event)));
                let mut receipt = Some(self.status(m, index, bubbles, overlay, saved));
                if bubbles {
                    item = if m.mine { item.items_end() } else { item.items_start() };
                    if followed {
                        item = item.pb(px(3.))
                    }
                    inner = inner
                        .relative()
                        .when(!standalone_sticker, |d| d.bg(rgb(if m.mine { p.mine } else { p.panel })))
                        .rounded(px(18.))
                        .px_4()
                        .py(px(10.))
                        .when(overlay, |d| d.p(px(6.)))
                        .when(standalone_sticker, |d| d.px_1().py_0())
                        .when(m.mine, |d| {
                            d.rounded_br(px(if followed { 10. } else { 5. }))
                                .when(grouped, |d| d.rounded_tr(px(8.)))
                        })
                        .when(!m.mine, |d| {
                            d.rounded_bl(px(if followed { 10. } else { 5. }))
                                .when(grouped, |d| d.rounded_tl(px(8.)))
                        })
                        .max_w(px(if small {
                            if side { (self.width - 52.).min(248.) } else { (self.width - 92.).min(410.) }
                        } else {
                            (self.width
                                - self.desk.width
                                - 416.
                                - if self.desk.pane.is_some() { 326. } else { 0. })
                            .clamp(252., 620.)
                        }));
                    if layout == Layout::Group && !m.mine && !grouped {
                        let name = self
                            .person_button(&m.sender, format!("group-sender-{index}"))
                            .self_start()
                            .max_w_full()
                            .min_w_0()
                            .gap_2()
                            .when(overlay, |d| d.px_1().pt_1())
                            .when(standalone_sticker, |d| d.px_2().py_1().bg(rgb(p.panel)).rounded_full())
                            .child(self.face(&m.sender, if small { 18. } else { 22. }))
                            .child(bold(m.sender.name.to_string(), 13., color).min_w_0().truncate());
                        inner = inner.child(name);
                    }
                } else {
                    inner = inner.flex_1().pr(px(if small {
                        43.
                    } else if self.width >= 1150. {
                        240.
                    } else {
                        142.
                    }));
                    if !grouped {
                        let mut header = self
                            .person_button(&m.sender, format!("name-{index}"))
                            .gap_2()
                            .child(
                                bold(m.sender.name.to_string(), if small { 14. } else { 16. }, color)
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(label(self.time(m.timestamp_ms), 12., p.sub).flex_none());
                        let simple_send = !small
                            && m.mine
                            && matches!(m.body, Body::Text(_) | Body::Spoiler { .. })
                            && matches!(m.delivery, Delivery::Sending { progress_percent: None });
                        if simple_send || compact_status && (m.mine || m.edited || saved) {
                            header = header.children(receipt.take());
                        }
                        if let Some(link) = self.thread_link(m, index, false) {
                            inner = inner.child(row().gap_1().child(header).child(link));
                        } else {
                            inner = inner.child(header);
                        }
                    }
                }
                if m.body != Body::Deleted
                    && let Some(reply) = &m.reply_to
                {
                    let target = reply.event.clone();
                    inner = inner.child(
                        self.hit(format!("quote-{index}"), t.reply, move |s, _, _| s.jump(target.clone()))
                            .border_l_2()
                            .border_color(rgb(p.accent))
                            .rounded(px(5.))
                            .bg(rgba(0x00000016))
                            .p_2()
                            .child(
                                col()
                                    .when_some(reply.sender.as_ref(), |d, a| {
                                        d.child(bold(a.name.to_string(), 13., p.accent))
                                    })
                                    .child(
                                        label(
                                            reply
                                                .preview
                                                .as_ref()
                                                .map(|v| self.preview_text(v))
                                                .unwrap_or_else(|| t.message.into()),
                                            13. * scale,
                                            p.fg,
                                        )
                                        .truncate(),
                                    ),
                            ),
                    )
                }
                let content = self.message_body(m, index, small);
                let inline = bubbles
                    && !m.emote
                    && compact_status
                    && !m.edited
                    && m.reply_to.is_none()
                    && matches!(&m.body,Body::Text(s) if !s.contains('\n') && s.chars().count() as f32*scale<(if small{14.}else{32.}) && links::contact_card(s).is_none());
                if inline {
                    inner = inner.child(
                        row()
                            .gap_3()
                            .items_end()
                            .child(content)
                            .children(receipt.take().map(|v| v.flex_none())),
                    )
                } else {
                    inner = inner.child(content)
                }
                if (bubbles
                    || saved
                    || change.is_some()
                    || m.edited
                    || (m.mine && (!grouped || !compact_status)))
                    && let Some(status) = receipt
                {
                    inner = inner.child(if standalone_sticker {
                        status.bg(rgb(p.panel)).rounded_full().px_2().py(px(2.))
                    } else if overlay {
                        status
                            .absolute()
                            .bottom(px(13.))
                            .right(px(14.))
                            .bg(rgba(0x101119d9))
                            .rounded_full()
                            .px_2()
                            .py(px(2.))
                    } else {
                        status
                    });
                }
                let avatar = if small { 32. } else { 40. };
                let quick = self.dialog.is_none()
                    && self.desk.selected_messages.is_empty()
                    && change.is_none()
                    && m.body != Body::Deleted;
                let waiting = change.is_some()
                    || self.pending(|cmd| match cmd {
                        Command::DeleteMessage { room, message, .. }
                        | Command::RetrySend { room, message } => room == &tl.room && message == &m.id,
                        Command::SetBookmarks { room, events, .. } => {
                            room == &tl.room && m.event.as_ref().is_some_and(|event| events.contains(event))
                        }
                        Command::SetPinned { room, event, .. } => {
                            room == &tl.room && m.event.as_ref() == Some(event)
                        }
                        _ => false,
                    });
                let swipe = self.desk.reply_swipe.offset(&m.id);
                let block = row()
                    .when(waiting, |d| d.opacity(0.65))
                    .when(m.mine && matches!(m.delivery, Delivery::Queued | Delivery::Sending { .. }), |d| {
                        d.opacity(0.73)
                    })
                    .id(format!("message-{}", m.event.as_ref().map_or(m.id.as_str(), EventId::as_str)))
                    .when(m.body == Body::Deleted, |d| {
                        d.on_mouse_down(gpui_kit::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    })
                    .when(m.body != Body::Deleted, |d| d.context_actions(self, Dialog::Message(m.clone())))
                    .items_start()
                    .gap_3()
                    .max_w_full()
                    .when(!bubbles, |d| {
                        d.w_full().child(if grouped {
                            div().w(px(avatar)).flex_none()
                        } else {
                            div().child(
                                self.person_button(&m.sender, format!("sender-{index}"))
                                    .child(self.face(&m.sender, avatar)),
                            )
                        })
                    })
                    .child(inner)
                    .relative()
                    .when_some(swipe, |d, (distance, _)| {
                        d.left(px(if m.mine { -distance } else { distance }))
                    })
                    .when(quick && bubbles, |d| {
                        d.child(
                            self.shortcuts(m, index, small)
                                .when(m.mine, |d| d.right(gpui_kit::relative(1.)).mr_1())
                                .when(!m.mine, |d| d.left(gpui_kit::relative(1.)).ml_1())
                                .top_0(),
                        )
                    });
                item = self
                    .swipe_to_reply(item, m)
                    .relative()
                    .when_some(swipe, |d, (distance, ready)| {
                        d.child(
                            center()
                                .absolute()
                                .top_2()
                                .size(px(30.))
                                .rounded_full()
                                .opacity((distance / 36.).min(1.))
                                .when(m.mine, |d| d.right_3())
                                .when(!m.mine, |d| d.left_3())
                                .bg(rgb(if ready { SUN } else { p.panel }))
                                .child(icon("reply", 18., if ready { INK } else { p.sub })),
                        )
                    })
                    .when(quick, |d| d.group("message"))
                    .child(block)
                    .when(quick && !bubbles, |d| {
                        d.child(self.shortcuts(m, index, small).right(px(inset)).top_0())
                    });
                if matches!(m.thread, Some(ThreadRelation::Root { .. }))
                    && let Some((go, name)) = self.discussion(m)
                {
                    let button = self
                        .hit(format!("thread-{index}"), t.thread_open, move |s, w, cx| {
                            s.show_discussion(go.clone(), w, cx)
                        })
                        .gap_2()
                        .py_1()
                        .px_2()
                        .bg(rgb(p.tint))
                        .rounded(px(12.))
                        .child(icon("messages-square", 15., p.accent))
                        .child(bold(name, 13., p.accent))
                        .child(icon("chevron-right", 15., p.accent));
                    item = item.child(
                        row()
                            .mt_1()
                            .when(!bubbles, |d| d.ml(px(avatar + 12.)))
                            .when(bubbles, |d| d.mx_2())
                            .when(bubbles && m.mine, |d| d.justify_end())
                            .child(button),
                    );
                }
                if m.body != Body::Deleted && !m.reactions.is_empty() {
                    let reactions = row()
                        .gap_1()
                        .flex_wrap()
                        .max_w_full()
                        .when(bubbles, |d| {
                            d.mt(px(if matches!(m.thread, Some(ThreadRelation::Root { .. })) {
                                3.
                            } else {
                                -9.
                            }))
                            .mx_3()
                        })
                        .when(!bubbles, |d| d.ml(px(avatar + 12.)).mt_2())
                        .children(m.reactions.iter().enumerate().map(|(i, r)| {
                            let cmd = Command::ToggleReaction {
                                room: tl.room.clone(),
                                message: m.id.clone(),
                                key: r.key.clone(),
                            };
                            let pending = r.pending
                                || self.pending(|c| {
                                    matches!(c,
                                Command::ToggleReaction {room,message,key}
                                if room == &tl.room && message == &m.id && key == &r.key)
                                });
                            let glyph = if r.key.as_ref() == "❤" { "❤️" } else { &r.key };
                            let text =
                                format!("{}  {}", picker::display_faces(glyph, self.lang), r.people.len());
                            self.hit(format!("reaction-{index}-{i}"), text.clone(), {
                                move |s, _, _| {
                                    if !pending {
                                        s.send(cmd.clone())
                                    }
                                }
                            })
                            .context_actions(self, Dialog::Info(Arc::clone(m), InfoKind::Reactions))
                            .gap_1()
                            .px(px(11.))
                            .h(px(30.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if r.mine { p.accent } else { p.bg }))
                            .bg(rgb(if r.mine { p.tint } else { p.soft }))
                            .when(pending, |d| d.opacity(0.62).child(icon("clock", 13., p.sub)))
                            .child(bold(
                                text,
                                13.,
                                if r.mine { p.accent } else { p.fg },
                            ))
                        }));
                    item = item.child(reactions);
                }
                self.selection_overlay(item, m, index)
            }
        }
    }
    fn change(&self, m: &Message) -> Option<Change> {
        if let Some(change) = m.change {
            return Some(change);
        }
        self.requests.jobs.borrow().iter().find_map(|j| match &j.cmd {
            Command::DeleteMessage { room, message, .. }
                if Some(room) == self.chat.as_ref() && message == &m.id && m.body != Body::Deleted =>
            {
                Some(Change::Deleting)
            }
            Command::EditMessage { room, message, .. }
                if Some(room) == self.chat.as_ref() && message == &m.id =>
            {
                Some(Change::Editing)
            }
            _ => None,
        })
    }
    fn status(&self, m: &Arc<Message>, index: usize, bubbles: bool, overlay: bool, saved: bool) -> Div {
        let t = self.t;
        let p = self.p;
        let mut status = row().gap_1().when(bubbles, |d| d.justify_end()).flex_wrap();
        if let Some(change) = self.change(m) {
            return status.child(icon("clock", 14., p.accent)).child(label(
                match change {
                    Change::Editing => t.editing_now,
                    Change::Deleting => t.deleting_now,
                },
                13.,
                p.fg,
            ));
        }
        if m.body == Body::Deleted {
            return status.when(bubbles, |d| d.child(label(self.time(m.timestamp_ms), 12., p.sub)));
        }
        if bubbles && let Some(link) = self.thread_link(m, index, overlay) {
            status = status.child(link);
        }
        if saved {
            status = status.child(icon("bookmark", 14., if overlay { WHITE } else { p.accent }));
        }
        if m.edited {
            status = status.child(label(t.edited, 12., p.sub))
        }
        let time = || label(self.time(m.timestamp_ms), 12., if overlay { WHITE } else { p.sub });
        if bubbles && !(m.mine && matches!(m.delivery, Delivery::Read { .. })) {
            status = status.child(time())
        }
        if m.mine {
            status = match &m.delivery {
                Delivery::Sent | Delivery::Delivered | Delivery::Read { .. } if m.event.is_none() => {
                    status.child(icon("clock", 14., p.sub)).child(label(t.sending, 12., p.fg))
                }
                Delivery::Sent | Delivery::Delivered => {
                    let (name, tip) = if m.delivery == Delivery::Delivered {
                        ("check-check", t.delivered)
                    } else {
                        ("check", t.sent_to_server)
                    };
                    status.child(
                        self.with_tip(
                            self.interactive(
                                format!("sent-{index}"),
                                tip,
                                show(Dialog::Info(Arc::clone(m), InfoKind::Message)),
                            )
                            .child(icon(
                                name,
                                16.,
                                if overlay { WHITE } else { p.sub },
                            )),
                            tip.into(),
                        ),
                    )
                }
                Delivery::Read { by } => status.child(
                    self.interactive(
                        format!("read-{index}"),
                        t.readers,
                        show(Dialog::Info(Arc::clone(m), InfoKind::Message)),
                    )
                    .gap_1()
                    .when(bubbles, |d| d.child(time()))
                    .child(icon("check-check", 16., if overlay { 0x68dafa } else { p.accent }))
                    .when(self.dialog.is_none(), |d| {
                        self.with_tip(d, t.read.replace("{}", &by.to_string()).into())
                    }),
                ),
                Delivery::Queued => {
                    let (ic, text) = if self.connection == Connection::Offline {
                        ("wifi-off", t.queued_offline)
                    } else {
                        ("clock", t.queued_server)
                    };
                    status.child(icon(ic, 14., p.accent)).child(label(text, 12., p.fg))
                }
                Delivery::Sending { progress_percent } => status
                    .child(icon("clock", 14., p.sub))
                    .when_some(*progress_percent, |d, n| {
                        d.child(
                            div().w(px(74.)).h(px(4.)).bg(rgb(p.edge)).rounded_full().child(
                                div()
                                    .w(px(0.74 * f32::from(n.min(100))))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(p.accent)),
                            ),
                        )
                    })
                    .child(label(
                        match progress_percent {
                            Some(100..) => t.finalizing.to_owned(),
                            Some(n) => format!("{n}%"),
                            None => t.sending.to_owned(),
                        },
                        12.,
                        p.fg,
                    )),
                Delivery::Failed(f) => {
                    let automatic = f.kind == FailureKind::ServerUnavailable;
                    let retrying = self.pending(|cmd| matches!(cmd,
                        Command::RetrySend { room, message } if message == &m.id && Some(room) == self.chat.as_ref()));
                    if retrying && !automatic {
                        return status.child(icon("clock", 14., p.sub)).child(label(t.sending, 12., p.fg));
                    }
                    if !automatic {
                        status = status.child(icon("circle-alert", 15., p.bad)).child(label(
                            self.failure(f.kind),
                            12.,
                            p.bad,
                        ));
                    }
                    if let Some(room) = &self.chat {
                        status = status
                            .child(
                                self.btn(
                                    if retrying { "clock" } else { "refresh-cw" },
                                    if automatic { t.retry_now } else { t.retry },
                                    send(Command::RetrySend { room: room.clone(), message: m.id.clone() }),
                                )
                                .id(("retry-post", index))
                                .when(!automatic, |d| d.bg(rgb(p.risk)))
                                .when(retrying, |d| d.opacity(0.65)),
                            )
                            .child(
                                self.tool(
                                    "trash-2",
                                    t.discard,
                                    send(Command::DiscardFailed {
                                        room: room.clone(),
                                        message: m.id.clone(),
                                    }),
                                )
                                .id(("discard-post", index)),
                            );
                    }
                    if automatic {
                        col()
                            .gap_1()
                            .min_w_0()
                            .max_w(px(360.))
                            .child(
                                row()
                                    .gap_2()
                                    .items_start()
                                    .child(icon("clock", 16., p.accent))
                                    .child(label(t.retry_automatic, 13., p.fg).min_w_0().flex_1()),
                            )
                            .child(status)
                    } else {
                        status
                    }
                }
            }
        }

        status
    }
    fn media_view(&self, v: &Media, m: &Message, small: bool, index: usize) -> Div {
        let t = self.t;
        let p = self.p;
        let media = v.clone();
        let mut view = col().gap_1();
        match &m.body {
            Body::Sticker(_) => {
                if self.media.failed.contains(&v.id) {
                    return self.retry_picture(&v.id);
                }
                let title = v.caption.as_deref().unwrap_or(t.sticker).to_string();
                let button = self
                    .hit(format!("sticker-{index}"), title.clone(), move |s, w, cx| {
                        s.show(Dialog::Image(media.clone()), w, cx)
                    })
                    .size(px(if small { 120. } else { 150. }))
                    .justify_center()
                    .when_some(self.picture(&v.id), |d, image| d.child(self.upload_image(&image)));
                return view.child(self.with_tip(button, title.into()));
            }
            Body::Image(_) | Body::Video(_) => {
                let video = matches!(&m.body, Body::Video(_));
                let key = v.thumbnail.as_ref().unwrap_or(&v.id);
                let picture = self.picture(key);
                if self.media.failed.contains(key) && !video {
                    return self.retry_picture(key);
                }
                let width = if small { 196. } else { 308. };
                let h = width * v.height.unwrap_or(9) as f32 / v.width.unwrap_or(16).max(1) as f32;
                view = view.child(
                    self.hit(format!("media-{index}"), t.play, move |s, w, cx| {
                        if video { s.open_video(&media) } else { s.show(Dialog::Image(media.clone()), w, cx) }
                    })
                    .w(px(width))
                    .max_w_full()
                    .h(px(h.clamp(100., 320.)))
                    .relative()
                    .overflow_hidden()
                    .justify_center()
                    .bg(rgb(p.side))
                    .when(
                        picture.is_none()
                            && !video
                            && self.slow(|cmd| matches!(cmd,Command::LoadMedia(id) if id==key)),
                        |d| d.child(icon("image", 24., p.sub)).child(self.hint(t.loading).ml_2()),
                    )
                    .when_some(picture, |d, i| {
                        d.child(img(i).size_full().object_fit(ObjectFit::Contain).rounded(px(12.)))
                    })
                    .when(video, |d| {
                        d.child(
                            center()
                                .absolute()
                                .gap_2()
                                .p_2()
                                .rounded_full()
                                .bg(rgb(INK))
                                .child(icon("play", 18., WHITE))
                                .child(label(duration(v.duration_ms.unwrap_or(0)), 12., WHITE)),
                        )
                    }),
                )
            }
            Body::Voice { waveform, .. } => {
                let Some(room) = &self.chat else { return view };
                let track = playback::Track::new(room, m.event.as_ref(), &m.sender, Arc::new(media));
                let (stage, pos) = self.voice_status(&track);
                let (glyph, action) = stage.control(t);
                let play = Rc::clone(&track);
                let total = v.duration_ms.unwrap_or_default();
                let bars = if small { 16 } else { 42 };
                view = view.child(
                    row()
                        .gap_2()
                        .py_1()
                        .child(
                            self.tinted_tool(glyph, action, INK, move |s, _, _| s.control_voice(&play, None))
                                .id(("listen", index))
                                .bg(rgb(SUN))
                                .text_color(rgb(INK)),
                        )
                        .child(row().children((0..bars).map(|i| {
                            let n = waveform.get(i * waveform.len() / bars).copied().unwrap_or(32);
                            let target = Rc::clone(&track);
                            self.interactive(format!("seek-{index}-{i}"), t.play, move |s, _, _| {
                                let from = total.saturating_mul(i as u64) / bars as u64;
                                s.control_voice(&target, Some(from))
                            })
                            .tab_index(-1)
                            .h(px(34.))
                            .w(px(4.))
                            .child(
                                div().rounded_full().w(px(2.)).h(px(4. + f32::from(n) / 10.)).bg(rgb(
                                    if total > 0 && pos as f64 / total as f64 > i as f64 / bars as f64 {
                                        p.accent
                                    } else {
                                        p.sub
                                    },
                                )),
                            )
                        })))
                        .child(self.speed_control(format!("speed-{index}")))
                        .child(label(
                            duration(if stage == playback::Stage::Playing || pos > 0 { pos } else { total }),
                            12.,
                            p.sub,
                        )),
                )
            }
            Body::File(_) => {
                view = view.child(
                    self.hit(format!("file-{index}"), t.save_file, move |s, _, _| {
                        s.request(Command::LoadMedia(media.id.clone()), Pending::Save(media.clone()))
                    })
                    .bg(rgb(p.soft))
                    .p_3()
                    .gap_3()
                    .child(icon("file-text", 28., p.accent))
                    .child(
                        col()
                            .child(bold(v.file_name.to_string(), 14., p.fg))
                            .when_some(v.size_bytes, |d, n| d.child(self.hint(chat::file_size(n)))),
                    )
                    .child(icon("download", 18., p.sub)),
                )
            }
            _ => {}
        }
        view.when_some(v.caption.as_ref(), |d, c| {
            if let Some(source) = &v.spoiler_source {
                return d.child(self.spoiler_view(m, c, source, small));
            }
            d.child(label(
                picker::display_faces(c, self.lang).into_owned(),
                (if small { 14. } else { 16. }) * f32::from(self.scale) / 100.,
                p.fg,
            ))
        })
    }

    fn focus_composer(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some() {
            self.close(w, cx);
        }
        let room = self.chat.clone();
        // The reply banner changes the list height. Finish focusing after the clicked row and its shortcuts
        // have moved.
        cx.on_next_frame(w, move |s, w, cx| {
            if s.chat == room && s.chat_visible() && !matches!(s.compose, Compose::New) {
                s.composer.update(cx, |i, cx| i.focus(w, cx));
            }
        });
    }
    fn reply_to(message: &Arc<Message>) -> impl Click + use<> {
        let message = message.clone();
        move |s, w, cx| {
            s.cancel_compose(w, cx);
            s.compose = Compose::Reply(message.clone());
            s.focus_composer(w, cx)
        }
    }
    pub(super) fn edit_message(message: &Arc<Message>) -> impl Click + use<> {
        let msg = message.clone();
        move |s, w, cx| {
            let Some(text) = editable_text(&msg) else { return };
            // The recording bar replaces the composer, so an edit cannot be typed there.
            if s.recording_here() {
                return;
            }
            if matches!(s.compose, Compose::Edit(..)) {
                s.cancel_compose(w, cx)
            }
            s.compose = Compose::Edit(msg.clone(), Box::new(s.draft(cx)));
            s.set_attachment(None, cx);
            s.desk.extra.clear();
            s.desk.tagged.clear();
            s.focus_composer(w, cx);
            s.set_draft_text(text, w, cx)
        }
    }
    fn shortcut(&self, index: usize, ic: &str, name: &'static str, action: impl Click) -> Button {
        self.hit(format!("quick-{ic}-{index}"), name, action)
            .size(px(32.))
            .justify_center()
            .child(icon(ic, 17., self.p.fg))
            .when(self.dialog.is_none(), |d| self.with_tip(d, name.into()))
    }
    fn shortcuts(&self, m: &Arc<Message>, index: usize, small: bool) -> Div {
        let p = self.p;
        let t = self.t;
        let small = small || !sent(m) || !self.current().is_some_and(|r| r.permissions.send);
        row()
            .absolute()
            .top_0()
            .p_1()
            .bg(rgb(p.panel))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_md()
            .invisible()
            .group_hover("message", |d| d.visible())
            .when(!small && self.width >= 1150., |d| {
                d.children(["👍", "❤️", "😂"].into_iter().map(|key| {
                    let key = key.to_string();
                    let reaction = key.clone();
                    let id = m.id.clone();
                    self.hit(format!("quick-{key}-{index}"), key.clone(), move |s, _, _| {
                        if let Some(room) = s.chat.clone() {
                            s.remember(&reaction);
                            s.send(Command::ToggleReaction {
                                room,
                                message: id.clone(),
                                key: reaction.as_str().into(),
                            })
                        }
                    })
                    .size(px(31.))
                    .justify_center()
                    .child(key)
                }))
            })
            .when(!small && self.current().is_some_and(|r| r.permissions.send), |d| {
                d.child(self.shortcut(index, "reply", t.reply, Self::reply_to(m)))
            })
            .when(!small && editable_text(m).is_some() && !self.recording_here(), |d| {
                d.child(self.shortcut(index, "pencil", edit_label(m, t), Self::edit_message(m)))
            })
            .when(!small, |d| {
                d.child(self.shortcut(index, "smile-plus", t.react, show(Dialog::React(m.id.clone()))))
            })
            .child(self.shortcut(index, "ellipsis", t.more, show(Dialog::Message(m.clone()))))
    }
    pub(super) fn actions(&self, m: &Arc<Message>) -> Div {
        let t = self.t;
        let p = self.p;
        let Some(room) = self.current() else { return self.hint(t.missing) };
        let id = room.id.clone();
        let mut d = col();
        if let Delivery::Failed(f) = &m.delivery {
            let automatic = f.kind == FailureKind::ServerUnavailable;
            let note = if automatic {
                label(t.retry_automatic, 14., p.fg).bg(rgb(p.tint))
            } else {
                label(self.failure(f.kind), 14., p.bad).bg(rgb(p.risk))
            };
            d = d.child(note.p_3().rounded(px(10.))).child(self.primary(
                "refresh-cw",
                if automatic { t.retry_now } else { t.retry },
                submit(Command::RetrySend { room: id.clone(), message: m.id.clone() }),
            ));
        }
        if let Body::Text(text) = &m.body {
            for (i, url) in addresses(text).enumerate() {
                let address = url.to_owned();
                let copy = address.clone();
                d = d
                    .child(
                        self.menu(
                            "link",
                            if i == 0 {
                                t.open_link.to_owned()
                            } else {
                                format!("{} · {}", t.open_link, url)
                            },
                            move |s, w, cx| {
                                s.close(w, cx);
                                if !s.visit_link(&address, w, cx) {
                                    s.platform.open_url(&address)
                                }
                            },
                        )
                        .id(("open-url", i)),
                    )
                    .child(
                        self.menu("copy", t.copy_address, move |s, w, cx| {
                            s.copy_text(copy.clone(), cx);
                            s.close(w, cx)
                        })
                        .id(("copy-url", i)),
                    )
                    .child(self.rule())
            }
        }
        let can_send = room.permissions.send && sent(m);
        if can_send {
            d = d
                .child(self.menu("smile-plus", t.react, show(Dialog::React(m.id.clone()))))
                .child(self.menu("reply", t.reply, Self::reply_to(m)));
        }
        if let Some((thread, name)) = self.discussion(m) {
            d = d.child(
                self.menu("messages-square", name, move |s, w, cx| s.show_discussion(thread.clone(), w, cx)),
            );
        }
        let editable = editable_text(m).is_some();
        if editable {
            d = d.when(!self.recording_here(), |d| {
                d.child(self.menu("pencil", edit_label(m, t), Self::edit_message(m)))
            });
            if let Body::Image(v) | Body::Video(v) | Body::File(v) = &m.body
                && v.caption.is_some()
            {
                d = d.child(self.menu(
                    "trash-2",
                    t.remove_caption,
                    show(Dialog::Confirm {
                        title: t.remove_caption.into(),
                        detail: t.remove_caption_detail.into(),
                        action: Command::EditMessage {
                            room: id.clone(),
                            message: m.id.clone(),
                            text: "".into(),
                            mentions: Mentions::default(),
                        },
                    }),
                ));
            }
        }
        if can_send || editable || matches!(m.delivery, Delivery::Failed(_)) {
            d = d.child(self.rule())
        }
        if let Body::Text(text)
        | Body::Spoiler { preview: text, .. }
        | Body::Poll(Poll { question: text, .. }) = &m.body
        {
            let text = text.clone();
            d = d.child(self.menu("copy", t.copy, move |s, w, cx| {
                s.copy_text(text.to_string(), cx);
                s.close(w, cx)
            }))
        }
        if let Body::Image(v)
        | Body::Sticker(v)
        | Body::Video(v)
        | Body::Voice { media: v, .. }
        | Body::File(v) = &m.body
        {
            let v = v.clone();
            d = d.child(self.menu("download", t.save_file, move |s, w, cx| {
                s.request(Command::LoadMedia(v.id.clone()), Pending::Save(v.clone()));
                s.close(w, cx)
            }))
        }
        if let Some(event) = &m.event
            && sent(m)
        {
            let saved = room.bookmarks.contains(event);
            let cmd = Command::MakeMessageLink { room: id.clone(), event: event.clone() };
            d = d
                .when(selection::selectable(m), |d| {
                    d.child(self.menu(
                        "arrow-right",
                        t.forward,
                        show(Dialog::Forward(Arc::from([event.clone()]))),
                    ))
                })
                .child(self.menu(
                    "bookmark",
                    if saved { t.unbookmark } else { t.save_for_me },
                    submit(Command::SetBookmarks {
                        room: id.clone(),
                        events: vec![event.clone()],
                        saved: !saved,
                    }),
                ))
                .when(selection::selectable(m) && self.recorder.is_none(), |d| {
                    let event = event.clone();
                    d.child(self.menu("circle-check", t.select_messages, move |s, w, cx| {
                        s.toggle_selection(&event, w, cx)
                    }))
                })
                .child(self.menu("link", t.copy_link, move |s, w, cx| {
                    s.close(w, cx);
                    s.request(cmd.clone(), Pending::CopyLink)
                }))
                .child(self.rule())
                .child(self.menu(
                    "message-circle-more",
                    t.mark_unread,
                    submit(Command::SetUnread { room: id.clone(), unread: true }),
                ))
                .when(room.permissions.pin, |d| {
                    d.child(self.menu(
                        "pin",
                        if m.pinned { t.unpin } else { t.pin },
                        submit(Command::SetPinned {
                            room: id.clone(),
                            event: event.clone(),
                            pinned: !m.pinned,
                        }),
                    ))
                });
        }
        if !m.reactions.is_empty() {
            d = d.child(self.menu(
                "heart",
                t.reactions,
                show(Dialog::Info(Arc::clone(m), InfoKind::Reactions)),
            ))
        }
        if sent(m) && (m.mine || self.readers(m).next().is_some()) {
            d = d.child(self.menu(
                "info",
                t.message_info,
                show(Dialog::Info(Arc::clone(m), InfoKind::Message)),
            ))
        }
        if !sent(m) {
            if m.mine && (m.event.is_none() || matches!(m.delivery, Delivery::Failed(_))) {
                d = d.child(self.rule()).child(self.menu(
                    "trash-2",
                    t.discard,
                    submit(Command::DiscardFailed { room: id, message: m.id.clone() }),
                ));
            }
            return d;
        }
        if m.can_delete || (!m.mine && m.event.is_some()) {
            d = d.child(self.rule())
        }
        if !m.mine
            && let Some(event) = &m.event
        {
            d = d.child(self.menu(
                "shield-alert",
                t.report,
                show(Dialog::Report(id.clone(), Some(event.clone()))),
            ))
        }
        if m.can_delete {
            d = d.child(
                self.menu(
                    "trash-2",
                    t.delete,
                    show(Dialog::Confirm {
                        title: t.delete.into(),
                        detail: format!("{} · {}\n{}", self.chat_title(room), m.sender.name, self.summary(m)),
                        action: Command::DeleteMessage { room: id, message: m.id.clone(), reason: None },
                    }),
                )
                .text_color(rgb(p.bad)),
            )
        }
        d
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_and_deletions_update_visible_results_in_any_arrival_order() {
        let mut message = example();
        let event = EventId::new("$saved");
        let mut rows = [FoundMessage {
            attachment: None,
            event: event.clone(),
            sender: message.sender.clone(),
            timestamp_ms: 0,
            content: PreviewContent::Text("before".into()),
        }];
        message.event = Some(event);
        message.edited = true;
        message.body = Body::Text("after".into());
        let update = TimelineItem::Message(Arc::new(message.clone()));
        sync_results(&mut rows, std::slice::from_ref(&update));
        assert_eq!(rows[0].content, PreviewContent::Text("after".into()));
        message.body = Body::Deleted;
        sync_results(&mut rows, &[TimelineItem::Message(Arc::new(message))]);
        assert_eq!(rows[0].content, PreviewContent::Deleted);
        sync_results(&mut rows, &[update]);
        assert_eq!(rows[0].content, PreviewContent::Deleted);
    }
    #[test]
    fn caption_updates_keep_video_controls_and_mask_hidden_search_text() {
        let media = Media {
            id: MediaId::new("movie"),
            thumbnail: None,
            file_name: "video.mp4".into(),
            caption: Some("Final [Spoiler]".into()),
            spoiler_source: Some("Final ||3-2||".into()),
            mime: "video/mp4".into(),
            size_bytes: None,
            width: None,
            height: None,
            duration_ms: None,
        };
        let mut row = FoundMessage {
            event: EventId::new("$video"),
            sender: example().sender,
            timestamp_ms: 0,
            content: PreviewContent::Video,
            attachment: None,
        };
        let mut gallery = row.clone();
        gallery.attachment = Some(Arc::new(Media { caption: None, spoiler_source: None, ..media.clone() }));
        let edit = Body::Video(media);
        update_result(&mut row, &edit);
        update_result(&mut gallery, &edit);
        assert_eq!(row.content, PreviewContent::Text("Final [Spoiler]".into()));
        assert!(row.attachment.is_none());
        assert_eq!(gallery.content, PreviewContent::Video);
        assert_eq!(gallery.attachment.as_ref().unwrap().caption.as_deref(), Some("Final [Spoiler]"));
        update_result(&mut gallery, &Body::Deleted);
        update_result(&mut gallery, &edit);
        assert!(gallery.attachment.is_none());
        assert_eq!(gallery.content, PreviewContent::Deleted);
    }

    #[test]
    fn code_preserves_urls() {
        for source in [
            "~~~sh\ncurl https://matrix.org\n~~~\n```\nhttps://matrix.org\n```",
            "run `curl https://matrix.org -v` or `curl https://example.org`",
            "> ```\n> curl https://matrix.org\n> ```",
            "    curl https://matrix.org",
        ] {
            assert_eq!(markdown(source), source);
        }
        assert_eq!(markdown("`a` https://matrix.org `b`"), "`a` <https://matrix.org> `b`");
    }
    #[test]
    fn text_the_parser_panics_on_stays_as_written() {
        let source = "a:\n===\n---\nb\n===";
        assert_eq!(markdown(source), source);
    }
    #[test]
    fn urls_keep_only_the_brackets_they_open() {
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        assert_eq!(markdown("(see https://example.org/page)"), "(see <https://example.org/page>)");
        assert_eq!(markdown(wiki), format!("<{wiki}>"));
        let source = format!("see {wiki}, [a]({wiki}) <{wiki}> or https://example.org/page).");
        assert!(addresses(&source).eq([wiki, wiki, wiki, "https://example.org/page"]));
    }
    #[test]
    fn each_new_echo_replaces_one_preview_before_finished() {
        let room = RoomId::new("chat");
        let mut requests = Requests::default();
        let send = || Pending::Post(room.clone(), Draft { text: "a".into(), ..Default::default() });
        let first = requests.start(send());
        let second = requests.start(send());
        let item = |id: &str, mine| {
            TimelineItem::Message(Arc::new(Message { id: MessageId::new(id), mine, ..example() }))
        };
        let timeline = |items: Vec<TimelineItem>| Timeline {
            room: room.clone(),
            focus: None,
            items: items.into(),
            history: History::Complete,
            newer: History::Complete,
        };
        let old = timeline(vec![item("before", true)]);
        let incoming = timeline(vec![item("older", true), item("before", true), item("other", false)]);
        requests.reconcile(Some(&old), &incoming);
        assert!(requests.echoed.is_empty());
        let one = timeline(vec![item("other", false), item("1", true)]);
        requests.reconcile(Some(&incoming), &one);
        requests.reconcile(Some(&one), &one);
        assert_eq!(requests.echoed, HashSet::from([first]));
        let both = timeline(vec![item("1", true), item("2", true)]);
        requests.reconcile(Some(&one), &both);
        assert_eq!(requests.echoed, HashSet::from([first, second]));
        assert!(requests.finish(first).is_some());
    }
    #[test]
    fn links_are_limited_to_web_and_matrix() {
        for link in ["https://salve.test", "http://example.org", "matrix:u/ana:matrix.org"] {
            assert!(allowed(link))
        }
        for link in [
            "mailto:ana@test",
            "javascript:alert(1)",
            "file:///test",
            "https:/",
            "matrix:",
            " https://example.org",
            "https://x\nfoo",
        ] {
            assert!(!allowed(link))
        }
        assert_eq!(markdown("**olá** https://matrix.org!"), "**olá** <https://matrix.org>!");
    }
    #[test]
    fn direct_chats_hide_setup_and_keep_subsequent_membership_and_security() {
        let mut me = example().sender;
        me.id = UserId::new("me");
        let mut peer = me.clone();
        peer.id = UserId::new("peer");
        let mut visitor = peer.clone();
        visitor.id = UserId::new("visitor");
        let event = |who: &Person, notice| TimelineItem::Notice {
            id: MessageId::new("notice"),
            who: who.clone(),
            timestamp_ms: 0,
            notice,
        };
        let day = TimelineItem::Day { timestamp_ms: 1 };
        let message = TimelineItem::Message(Arc::new(example()));
        let raw = Arc::new(Timeline {
            focus: None,
            newer: History::Complete,
            room: RoomId::new("r"),
            history: History::Complete,
            items: Arc::from([
                TimelineItem::Day { timestamp_ms: 0 },
                event(&peer, Notice::Created),
                event(&peer, Notice::Joined),
                event(&peer, Notice::Invited(me.clone())),
                day.clone(),
                event(&peer, Notice::EncryptionEnabled),
                message.clone(),
                event(&me, Notice::Joined),
                event(&me, Notice::Left),
                event(&me, Notice::Joined),
                event(&visitor, Notice::Joined),
            ]),
        });
        let direct = direct_history(Arc::clone(&raw), &me.id, &peer.id);
        assert_eq!(
            direct.items.as_ref(),
            &[
                day,
                event(&peer, Notice::EncryptionEnabled),
                message,
                event(&me, Notice::Left),
                event(&me, Notice::Joined),
                event(&visitor, Notice::Joined),
            ]
        );
        assert_eq!(raw.items.len(), 11);
        assert!(Arc::ptr_eq(&raw, &direct_history(Arc::clone(&raw), &me.id, &visitor.id)));
    }
    #[test]
    fn protected_messages_and_setup_do_not_hide_readable_text() {
        let mut msg = example();
        let readable = TimelineItem::Message(Arc::new(msg.clone()));
        msg.body = Body::Undecryptable;
        let setup = TimelineItem::Notice {
            id: MessageId::new("notice"),
            who: msg.sender.clone(),
            timestamp_ms: 0,
            notice: Notice::Created,
        };
        let locked = TimelineItem::Message(Arc::new(msg));
        let raw = Arc::new(Timeline {
            focus: None,
            newer: History::Complete,
            room: RoomId::new("r"),
            items: Arc::from([setup.clone(), setup, locked.clone(), locked, readable.clone()]),
            history: History::Complete,
        });
        let collapsed = project(raw.clone());
        assert_eq!(collapsed.items.len(), 3);
        assert_eq!(collapsed.items.last(), Some(&readable));
        assert_eq!(raw.items.len(), 5);
    }
    #[test]
    fn calls_stay_visible_between_activity_summaries() {
        let event = |id: &str, notice| TimelineItem::Notice {
            id: MessageId::new(id),
            who: example().sender,
            timestamp_ms: 1,
            notice,
        };
        let call = event("ring", Notice::Call(CallOutcome::Missed));
        let raw = Arc::new(Timeline {
            focus: None,
            newer: History::Complete,
            room: RoomId::new("r"),
            items: Arc::from([
                event("create", Notice::Created),
                event("join", Notice::Joined),
                call.clone(),
                event("leave", Notice::Left),
            ]),
            history: History::Complete,
        });
        let visible = project(raw);
        assert_eq!(visible.items.len(), 3);
        assert_eq!(visible.items[1], call);
    }
    #[test]
    fn markers_require_a_message_below() {
        let msg = TimelineItem::Message(Arc::new(example()));
        let day = TimelineItem::Day { timestamp_ms: 1 };
        let raw = Arc::new(Timeline {
            focus: None,
            newer: History::Complete,
            room: RoomId::new("r"),
            items: Arc::from([TimelineItem::NewMessages, msg, TimelineItem::NewMessages, day.clone()]),
            history: History::Complete,
        });
        let visible = project(raw);
        assert_eq!(visible.items.len(), 3);
        assert_eq!(visible.items[0], TimelineItem::NewMessages);
        assert_eq!(visible.items[2], day);
    }
    #[test]
    fn pagination_not_confused_with_new_messages() {
        let message = |id: &str| {
            TimelineItem::Message(Arc::new(Message { id: MessageId::new(id.to_owned()), ..example() }))
        };
        let timeline = |items: Vec<TimelineItem>| Timeline {
            focus: None,
            newer: History::Complete,
            room: RoomId::new("r"),
            items: items.into(),
            history: History::Loading,
        };
        let old = timeline(vec![message("1")]);
        assert!(events::prepended(&old, &timeline(vec![message("0"), message("1")])));
        assert!(!events::prepended(&old, &timeline(vec![message("1"), message("2")])));
    }
    #[test]
    fn live_view_keeps_anchor_and_counts_each_later_reader_once() {
        let who = |name: &'static str| Person { id: UserId::new(name), name: name.into(), avatar: None };
        let msg = |id: &'static str, event: &'static str, read_by: Vec<Person>| Message {
            id: MessageId::new(id),
            event: Some(EventId::new(event)),
            read_by: read_by.into_iter().map(|person| ReadReceipt { person, timestamp_ms: None }).collect(),
            ..example()
        };
        let timeline = |messages: Vec<Message>| Timeline {
            room: RoomId::new("r"),
            items: messages.into_iter().map(|m| TimelineItem::Message(Arc::new(m))).collect(),
            focus: None,
            newer: History::Complete,
            history: History::Complete,
        };
        let target = msg("temporary", "$same", vec![]);
        let old = timeline(vec![target.clone()]);
        let live = timeline(vec![
            msg("temporary", "$earlier", vec![who("before")]),
            msg("new", "$same", vec![who("Bia")]),
            msg("last", "$later", vec![who("Bia"), who("Lu"), target.sender.clone()]),
        ]);
        assert!(readers(&live.items, &target).map(|r| r.person.name.as_ref()).eq(["Bia", "Lu"]));
        let top =
            events::restore_anchor(&old, &live, gpui_kit::ListOffset { item_ix: 1, offset_in_item: px(18.) })
                .unwrap();
        assert_eq!(top.item_ix, 2);
        assert_eq!(top.offset_in_item, px(18.));
    }
    #[test]
    fn changes_wait_for_confirmation_before_forwarding() {
        let mut m = example();
        m.event = Some(EventId::new("$ok"));
        assert!(sent(&m));
        for change in [Change::Editing, Change::Deleting] {
            m.change = Some(change);
            assert!(!sent(&m));
        }
        m.change = None;
        assert!(sent(&m));
    }

    #[test]
    fn forwarding_requires_acknowledgement() {
        let mut m = example();
        m.delivery = Delivery::Sent;
        assert!(!sent(&m));
        m.event = Some(EventId::new("$ok"));
        assert!(sent(&m));
        m.delivery = Delivery::Queued;
        assert!(!sent(&m));
        m.delivery = Delivery::Sending { progress_percent: Some(98) };
        assert!(!sent(&m));
    }
    #[test]
    fn incoming_receipt_tracks_the_event_without_waiting_for_unread_counts() {
        use crate::events::{ReadTarget, read_target};
        let mut m = example();
        let target = |m: &Message| read_target(&TimelineItem::Message(Arc::new(m.clone())), false);
        assert!(target(&m).is_none());
        m.event = Some(EventId::new("$first"));
        let first = target(&m);
        assert!(matches!(&first,Some(ReadTarget::Message(id)) if id.as_str()=="$first"));
        m.event = Some(EventId::new("$second"));
        assert!(first != target(&m));
        m.mine = true;
        assert!(target(&m).is_none());
        m.mine = false;
        m.body = Body::Undecryptable;
        assert!(target(&m).is_none());
    }
    fn example() -> Message {
        Message {
            event: None,
            mentions: Arc::default(),
            mentions_me: false,
            pinned: false,
            read_by: Arc::default(),
            id: MessageId::new("one"),
            sender: Person { id: UserId::new("@a:test"), name: "A".into(), avatar: None },
            mine: false,
            timestamp_ms: 0,
            body: Body::Text("a".into()),
            reply_to: None,
            thread: None,
            reactions: Arc::default(),
            change: None,
            emote: false,
            edited: false,
            delivery: Delivery::Sent,
            can_edit: false,
            can_delete: false,
        }
    }
    #[test]
    fn a_pending_message_shows_its_header_after_a_thread_reply() {
        let mut msg = example();
        msg.mine = true;
        assert!(continues_header(&TimelineItem::Message(Arc::new(msg.clone())), 100));
        msg.thread = Some(ThreadRelation::Reply { root: EventId::new("$root") });
        assert!(!continues_header(&TimelineItem::Message(Arc::new(msg)), 100));
    }
    #[test]
    fn grouping_respects_sender_time_and_read_marker() {
        let mut msg = example();
        let previous = TimelineItem::Message(Arc::new(msg.clone()));
        msg.edited = true;
        msg.timestamp_ms = 299_999;
        assert!(consecutive(&previous, &msg));
        assert!(!consecutive(&TimelineItem::NewMessages, &msg));
        msg.timestamp_ms = 300_000;
        assert!(!consecutive(&previous, &msg));
        msg.timestamp_ms = 100;
        msg.sender.id = UserId::new("@b:test");
        assert!(!consecutive(&previous, &msg));
    }
}
