//! The address book is private to one Matrix account. Store only identifiers.
//! No phone contacts, profile queries on sync, invitations or presence requests.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::parse_user,
    session::Session,
};
use futures_util::StreamExt;
use matrix_sdk::ruma::{
    OwnedUserId,
    events::{GlobalAccountDataEvent, macros::EventContent},
    serde::Raw,
};
use salve_api::{Event, Failure, FailureKind, Outcome, UserId};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, rc::Rc};

pub(crate) const CAPACITY: usize = 200;

#[derive(Clone, Default, Serialize, Deserialize, EventContent)]
#[ruma_event(type = "io.github.ctrespoo.salve.contacts", kind = GlobalAccountData)]
#[serde(deny_unknown_fields)]
struct ContactsEventContent {
    users: BTreeSet<OwnedUserId>,
}

// Observe even an unknown schema. A typed handler alone would silently skip it
// and let a superseded list continue to authorize encrypted replies.
#[derive(Clone, Serialize, Deserialize, EventContent)]
#[ruma_event(type = "io.github.ctrespoo.salve.contacts", kind = GlobalAccountData)]
#[serde(transparent)]
struct ContactUpdateEventContent {
    data: Raw<ContactsEventContent>,
}

impl ContactsEventContent {
    fn update(&mut self, user: OwnedUserId, saved: bool) -> Result<bool> {
        if !saved {
            return Ok(self.users.remove(&user));
        }
        if self.users.contains(&user) {
            return Ok(false);
        }
        if self.users.len() >= CAPACITY {
            return Err(Failure::new(FailureKind::ContactLimit { limit: CAPACITY }, "Contact limit reached"));
        }
        Ok(self.users.insert(user))
    }

    fn publish(&self, session: &Session) {
        let Some(me) = session.client.user_id() else { return };
        let ids = self
            .users
            .iter()
            .filter(|id| *id != me)
            .take(CAPACITY)
            .map(|user| UserId::new(user.as_str()))
            .collect();
        session.social.contacts(&self.users);
        session.emit(Event::Contacts(ids));
    }
}

pub(crate) async fn watch(ctx: &Ctx, session: &Rc<Session>) {
    let observer = session.client.observe_events::<GlobalAccountDataEvent<ContactUpdateEventContent>, ()>();
    let mut changes = observer.subscribe();
    if let Ok(Some(raw)) = session.client.account().account_data::<ContactsEventContent>().await
        && let Ok(list) = raw.deserialize()
    {
        list.publish(session);
    }
    let owner = Rc::clone(session);
    session.spawn(ctx, async move {
        let _guard = observer;
        while let Some((event, ())) = changes.next().await {
            match event.content.data.deserialize() {
                Ok(list) => list.publish(&owner),
                Err(_) => {
                    // Preserve the last readable address book for display only.
                    owner.social.invalidate();
                    owner.social.contacts(&BTreeSet::new());
                }
            }
        }
    });
}

impl Session {
    pub(crate) async fn set_contact(&self, id: &UserId, saved: bool) -> Result<Outcome> {
        let user = parse_user(id)?;
        let me = self.own_user()?;
        if saved && (user == me || self.is_ignored(&user)) {
            return Err(Failure::new(FailureKind::PermissionDenied, "Cannot add this account"));
        }

        // Serialize changes here. Read the latest server copy even if our sync
        // is delayed. On invalid or newer schemas, leave the list untouched.
        let _turn = self.contact_updates.lock().await;
        let stored = self.client.account().fetch_account_data_static::<ContactsEventContent>().await;
        let mut list = match stored.map_err(error::sdk)? {
            Some(raw) => raw.deserialize().map_err(error::unexpected)?,
            None => ContactsEventContent::default(),
        };
        if list.update(user, saved)? {
            self.client.account().set_account_data(list.clone()).await.map_err(error::sdk)?;
        }
        list.publish(self);
        Ok(Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_book_is_bounded_and_handles_repeated_saves() {
        let mut list = ContactsEventContent::default();
        let id = |n| OwnedUserId::try_from(format!("@person{n}:example.org")).unwrap();
        for i in 0..CAPACITY {
            assert!(list.update(id(i), true).unwrap());
        }
        assert!(!list.update(id(1), true).unwrap());
        assert!(matches!(
            list.update(id(CAPACITY), true).unwrap_err().kind,
            FailureKind::ContactLimit { .. }
        ));
        assert!(list.update(id(0), false).unwrap());
        assert!(!list.update(id(0), false).unwrap());
        assert!(list.update(id(CAPACITY), true).unwrap());
    }

    #[test]
    fn only_ids_are_saved_and_unknown_formats_are_not_overwritten() {
        let input = serde_json::json!({"users": ["@ana:example.org", "@ana:example.org"]});
        let list: ContactsEventContent = serde_json::from_value(input).unwrap();
        assert_eq!(serde_json::to_value(list).unwrap(), serde_json::json!({"users": ["@ana:example.org"]}));
        for invalid in [
            serde_json::json!({"users": ["alice"]}),
            serde_json::json!({"users": [], "extra": true}),
            serde_json::json!({}),
        ] {
            assert!(serde_json::from_value::<ContactsEventContent>(invalid).is_err());
        }
    }
}
