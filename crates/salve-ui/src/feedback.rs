use super::*;

// History, sends, media and calls have their own progress indicators. Reserve transient feedback for other
// commands.
const WAIT_MS: i64 = 240;
fn activity(cmd: &Command, t: &Texts) -> Option<&'static str> {
    use Command::*;
    Some(match cmd {
        CreateGroup { .. } => t.creating_group,
        CreateChannel { .. } => t.creating_channel,
        CreateCategory { .. } => t.creating_category,
        CreateCommunity { .. } => t.creating_space,
        StartDirect(_) => t.opening_chat,
        Join(_) | JoinByAddress(_) => t.joining_room,
        Leave(_) => t.leaving_room,
        Invite { .. } => t.sending_invites,
        FindPeople { .. } | BrowseDirectory { .. } => t.searching_now,
        SetInviteRequest { .. } | RespondToRequest { .. } => t.submitting,
        ManageDirectory { change: DirectoryChange::Inspect | DirectoryChange::CopyAlias(_), .. } => t.loading,
        ManageDirectory { .. } | OrganizeSpace { .. } | SetStickerPackEnabled { .. } => t.saving_changes,
        ToggleReaction { .. } => t.sending_reaction,
        DeleteMessage { .. } => t.deleting_now,
        EditMessage { .. } => t.editing_now,
        SetPinned { .. } => t.pinning_now,
        Forward { .. } => t.forwarding_now,
        EnableEncryption(_) => t.securing_now,
        SetAvatar(_) | SetRoomAvatar { .. } | UploadProfileImage { .. } => t.photo_now,
        SetRole { .. } | Kick { .. } | Ban { .. } | Unban { .. } => t.moderation_now,
        KeywordAlerts(KeywordChange::Inspect) => t.loading,
        KeywordAlerts(KeywordChange::Add(_) | KeywordChange::Remove(_)) => t.saving_changes,
        SetDisplayName(_)
        | UpdateRecognition { .. }
        | SetProfileStyle(_)
        | SetDeviceStyle(_)
        | SetSocialSharing(_)
        | SetPresence { .. }
        | RenameDevice { .. }
        | UpdateRoom { .. }
        | SetHistoryAccess { .. }
        | SetRoomNickname { .. }
        | SetNotifications { .. }
        | SetArchived { .. }
        | SetChatPinned { .. }
        | EditChatList { .. }
        | SetBookmarks { .. }
        | SetFavourite { .. }
        | SetUnread { .. }
        | SetContact { .. }
        | SetIgnored { .. }
        | SelectCamera(_)
        | SelectSpeaker(_)
        | SelectMicrophone(_) => t.saving_changes,
        RetrySend { .. } | CreatePoll { .. } | SendSticker { .. } | SendLocation { .. } => t.sending,
        Vote { .. } | EndPoll { .. } => t.submitting,
        LeaveCall => t.leave_voice_now,
        MakeMessageLink { .. }
        | MakeInviteLink(_)
        | FocusMessage { .. }
        | FocusLatest(_)
        | Watch(_)
        | StopWatching
        | LoadActivity { .. } => t.loading,
        Report { .. }
        | DiscardFailed { .. }
        | StartVerification { .. }
        | ConfirmVerification { .. }
        | AcceptVerification(_)
        | CancelVerification(_)
        | EnableRecovery
        | Recover { .. }
        | SignOut
        | SignOutDevice { .. }
        | StartShare { .. }
        | StopShare
        | DeclineCall(_)
        | SetCamera(_)
        | SetMicrophoneProcessing(_)
        | SetMicrophone(_)
        | PushToTalk { .. }
        | SetDeafened(_) => t.submitting,
        SignInWithPassword { .. }
        | SignInWithBrowser { .. }
        | Register { .. }
        | CancelSignIn
        | DiscoverProvider { .. }
        | SocialFocus { .. }
        | LoadProfileStyle
        | LoadDeviceStyle
        | LoadProfile(_)
        | LoadProfileImage { .. }
        | WatchRecognition(_)
        | WatchMembers(_)
        | UnwatchMembers(_)
        | RefreshSecurity
        | LoadStickerPacks(_)
        | LoadTextDrafts
        | SaveTextDraft(_)
        | OpenTimeline(_)
        | CloseTimeline(_)
        | OpenThread(_)
        | CloseThread(_)
        | LoadThreadHistory(_)
        | ReplyInThread { .. }
        | ReadThread { .. }
        | LoadOlder(_)
        | LoadNewer(_)
        | FindByDate { .. }
        | SearchMessages { .. }
        | FindMessages(_)
        | ListThreads { .. }
        | LoadPinned(_)
        | LoadBookmarks { .. }
        | BrowseShared { .. }
        | MarkRead(_)
        | SetChatPrivacy(_)
        | ReadThrough { .. }
        | SetTyping { .. }
        | SendText { .. }
        | SendEmote { .. }
        | SendFile { .. }
        | SendVoice { .. }
        | LoadMedia(_)
        | JoinCall { .. }
        | RefreshShareSources
        | RefreshMediaDevices
        | SetParticipantVolume { .. }
        | SetShareVolume { .. } => return None,
    })
}
pub(super) struct Job {
    pub id: RequestId,
    pub cmd: Command,
    since: i64,
    slow: bool,
    visible: bool,
    transferring: bool,
}
impl Job {
    fn reveal(&mut self, now: i64) -> bool {
        if self.visible || now.saturating_sub(self.since) < WAIT_MS {
            return false;
        }
        self.visible = true;
        true
    }
}
impl Salve {
    pub(super) fn request(&self, cmd: Command, op: Pending) {
        let track = matches!(op, Pending::SendContact(_))
            || matches!(cmd, Command::LoadProfile(_) | Command::LoadProfileStyle | Command::LoadDeviceStyle)
            || activity(&cmd, self.t).is_some();
        let local = matches!(
            cmd,
            Command::OpenTimeline(_)
                | Command::LoadMedia(_)
                | Command::SearchMessages { .. }
                | Command::LoadPinned(_)
                | Command::LoadBookmarks { .. }
                | Command::BrowseShared { .. }
                | Command::WatchMembers(_)
                | Command::SetParticipantVolume { .. }
                | Command::SetShareVolume { .. }
        );
        if track
            && !matches!(cmd, Command::EditMessage { .. })
            && self
                .requests
                .jobs
                .borrow()
                .iter()
                .any(|j| j.cmd == cmd && self.requests.pending.borrow().contains_key(&j.id))
        {
            return;
        }
        let transferring = matches!(op, Pending::Save(_) | Pending::Listen | Pending::Video(_));
        let id = self.requests.start(op);
        if track || local || transferring {
            self.requests.jobs.borrow_mut().push(Job {
                id,
                cmd: match &cmd {
                    // Keep authentication data out of presentation state.
                    Command::SignOutDevice { device, .. } => {
                        Command::SignOutDevice { device: device.clone(), password: None }
                    }
                    Command::Recover { .. } => Command::Recover { key: Secret::new("") },
                    _ => cmd.clone(),
                },
                since: self.platform.now_ms(),
                slow: false,
                visible: false,
                transferring,
            });
        }
        if let Some(Pending::Post(_, d)) = self.requests.pending.borrow().get(&id)
            && let Some(file) = &d.file
            && let Some(format) = ImageFormat::from_mime_type(&file.mime)
        {
            let image = if self.attachment.as_ref().is_some_and(|a| Arc::ptr_eq(&a.bytes, &file.bytes)) {
                self.attachment_preview.clone()
            } else {
                None
            };
            self.requests.previews.borrow_mut().insert(
                id,
                image.unwrap_or_else(|| Arc::new(Image::from_bytes(format, file.bytes.to_vec()))),
            );
        }
        self.backend.send(id, cmd)
    }
    pub(super) fn pending(&self, matches: impl Fn(&Command) -> bool) -> bool {
        self.requests.jobs.borrow().iter().any(|j| matches(&j.cmd))
    }
    pub(super) fn slow(&self, matches: impl Fn(&Command) -> bool) -> bool {
        self.requests.jobs.borrow().iter().any(|j| j.visible && matches(&j.cmd))
    }
    pub(super) fn has_form_footer(&self) -> bool {
        matches!(
            self.dialog,
            Some(
                Dialog::Group
                    | Dialog::Availability
                    | Dialog::Recover
                    | Dialog::NewPoll(_)
                    | Dialog::Location(_)
                    | Dialog::Community
                    | Dialog::Category(_)
                    | Dialog::Channel(_)
                    | Dialog::Invite(_)
                    | Dialog::Rename(_)
                    | Dialog::Revoke(..)
                    | Dialog::Report(..)
                    | Dialog::ConfirmContact { .. }
                    | Dialog::Confirm { .. }
            )
        )
    }
    pub(super) fn footer_progress(&self) -> Option<&'static str> {
        if !self.has_form_footer() {
            return None;
        }
        self.requests.jobs.borrow().iter().find(|j| j.visible && self.form.pending.contains(&j.id)).and_then(
            |j| match j.cmd {
                Command::SendText { .. } => Some(self.t.sending),
                _ => activity(&j.cmd, self.t),
            },
        )
    }
    pub(super) fn saving(&self) -> bool {
        !self.form.pending.is_empty()
    }
    pub(super) fn submit_form(&mut self, cmd: Command, w: &mut Window, cx: &mut Cx) {
        if self.saving() {
            return;
        }
        self.error = None;
        self.form.search_after = None;
        self.requests.pending.get_mut().retain(|_, op| !matches!(op, Pending::People));
        if let Command::CreateCommunity { name, .. } = &cmd {
            self.form.creating = Some(name.clone());
        }
        if matches!(
            cmd,
            Command::CreateCommunity { .. } | Command::CreateChannel { .. } | Command::CreateCategory { .. }
        ) {
            self.form.previous_rooms = Some(self.rooms.clone());
        }
        let before = self.requests.seq.get();
        self.send(cmd);
        self.wait_form(before, w, cx)
    }
    pub(super) fn wait_form(&mut self, before: u64, w: &mut Window, cx: &mut Cx) {
        if before != self.requests.seq.get() {
            self.form.failed = false;
            self.error = None
        }
        self.form.pending.extend((before + 1..=self.requests.seq.get()).map(RequestId));
        if self.saving() {
            self.desk.tip = None;
            self.layer.focus(w, cx)
        }
    }
    pub(super) fn complete_job(&mut self, id: RequestId, ok: bool) {
        let jobs = self.requests.jobs.get_mut();
        if let Some(i) = jobs.iter().position(|v| v.id == id) {
            let job = jobs.remove(i);
            if ok
                && !self.form.failed
                && (job.visible || matches!(job.cmd, Command::SetBookmarks { .. }))
                && activity(&job.cmd, self.t) == Some(self.t.saving_changes)
            {
                self.desk.saved_until = self.platform.now_ms() + 1700
            }
        }
    }
    pub(super) fn update_feedback(&mut self, cx: &mut Cx) {
        let now = self.platform.now_ms();
        let live = self.requests.pending.get_mut();
        let jobs = self.requests.jobs.get_mut();
        jobs.retain(|job| live.contains_key(&job.id));
        for job in jobs {
            if !job.slow && now.saturating_sub(job.since) >= 8000 {
                job.slow = true;
                cx.notify()
            }
            if job.reveal(now) {
                cx.notify()
            }
        }
        if self.desk.saved_until != 0 && now >= self.desk.saved_until {
            self.desk.saved_until = 0;
            cx.notify()
        }
    }
    pub(super) fn notice_container(&self) -> Div {
        let sidebar = if self.narrow() || self.page != Page::Chat { 0. } else { self.desk.width + 80. };
        let available = self.width - sidebar;
        let width =
            if available >= 810. { (available - 452.).min(520.) } else { (available - 24.).min(430.) };
        div()
            .absolute()
            .top(px(8.))
            .left(px(sidebar + (available - width) * 0.5))
            .w(px(width))
            .on_children_prepainted(self.video.rounded_cover(12))
    }
    pub(super) fn rejection_notice(&self, text: &str) -> Div {
        let p = self.p;
        let tone = p.bad;
        self.notice_container().child(
            row()
                .gap_2()
                .px_3()
                .py_1()
                .rounded(px(12.))
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(tone))
                .shadow_md()
                .child(icon("circle-alert", 18., tone))
                .child(label(text.trim().to_owned(), 14., p.fg).min_w_0().flex_1())
                .child(self.tool("x", self.t.close, |s, _, _| s.desk.rejected = None).id("close-rejected")),
        )
    }
    pub(super) fn waiting_on_mutation(&self) -> bool {
        self.requests.jobs.borrow().iter().any(|j| j.slow &&
            matches!(&j.cmd, Command::DeleteMessage{room,..} | Command::ToggleReaction{room,..} | Command::EditMessage{room,..} if Some(room)==self.chat.as_ref()))
    }
    pub(super) fn joining(&self) -> Option<RoomId> {
        let pending = self.requests.pending.borrow();
        self.requests.jobs.borrow().iter().find_map(|j| match &j.cmd {
            Command::Join(room) if pending.contains_key(&j.id) => Some(room.clone()),
            _ => None,
        })
    }
    pub(super) fn feedback(&self) -> Option<Div> {
        let jobs = self.requests.jobs.borrow();
        let job = jobs.iter().rev().find(|j| {
            j.visible
                && !matches!(&j.cmd, Command::ToggleReaction { room, message, key }
                    if self.timeline.as_ref().is_some_and(|t| t.room == *room && t.items.iter().any(|item|
                        matches!(item, TimelineItem::Message(m) if m.id == *message && m.reactions.iter().any(|r| r.key == *key && r.pending)))))
                && (!matches!(j.cmd, Command::LeaveCall) || self.desk.leaving.is_some())
                && !matches!(
                    j.cmd,
                    Command::FindPeople { .. } |Command::BrowseDirectory{..}
                        | Command::Join(_)
                        | Command::RetrySend { .. }
                        | Command::EditMessage { .. }
                        | Command::DeleteMessage { .. }
                )
                && (j.transferring || activity(&j.cmd, self.t).is_some())
                && (!self.saving() || self.form.pending.contains(&j.id))
        });
        if self.footer_progress().is_some() {
            return None;
        }
        let (ic, text, tone) = if let Some(j) = job {
            (
                "clock",
                if j.transferring {
                    self.t.loading
                } else if matches!(j.cmd, Command::LeaveCall)
                    && self.desk.leaving.as_ref().is_some_and(|c| c.microphone)
                {
                    self.t.leaving_live
                } else {
                    activity(&j.cmd, self.t)?
                },
                self.p.accent,
            )
        } else if self.desk.saved_until != 0 && self.error.is_none() && !self.saving() {
            ("circle-check", self.t.changes_saved, self.p.ok)
        } else {
            return None;
        };
        Some(
            center()
                .flex_none()
                .gap_2()
                .py_1()
                .px_3()
                .bg(rgb(self.p.panel))
                .child(icon(ic, 16., tone))
                .child(bold(text, 13., self.p.fg).min_w_0().truncate()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slow_job_reveals_once_and_uses_current_language() {
        let mut job = Job {
            id: RequestId(1),
            cmd: Command::CreateGroup { name: "G".into(), avatar: None, invite: vec![] },
            since: 100,
            slow: false,
            transferring: false,
            visible: false,
        };
        assert!(!job.reveal(100 + WAIT_MS - 1));
        assert!(job.reveal(100 + WAIT_MS));
        assert!(!job.reveal(2000));
        for &lang in Language::ALL {
            let t = lang.texts();
            assert_eq!(activity(&job.cmd, t), Some(t.creating_group));
            assert_eq!(activity(&Command::OpenTimeline(RoomId::new("r")), t), None);
            assert_eq!(activity(&Command::LoadProfileStyle, t), None);
            assert_eq!(activity(&Command::LoadDeviceStyle, t), None);
            assert_eq!(activity(&Command::LoadProfile(UserId::new("@a:example.org")), t), None);
        }
    }
}
