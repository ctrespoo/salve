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
    api::{client::config::get_global_account_data, error::ErrorKind},
    events::{GlobalAccountDataEvent, macros::EventContent},
};
use salve_api::{Event, Failure, FailureKind, Outcome, UserId};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, rc::Rc};

const TYPE: &str = "io.github.ctrespoo.salve.contacts";
const CAPACITY: usize = 200;

#[derive(Clone, Default, Serialize, Deserialize, EventContent)]
#[ruma_event(type = "io.github.ctrespoo.salve.contacts", kind = GlobalAccountData)]
#[serde(deny_unknown_fields)]
struct ContactsEventContent {
    users: BTreeSet<OwnedUserId>,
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
        session.emit(Event::Contacts(ids));
    }
}

pub(crate) async fn watch(ctx: &Ctx, session: &Rc<Session>) {
    let observer = session.client.observe_events::<GlobalAccountDataEvent<ContactsEventContent>, ()>();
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
            event.content.publish(&owner);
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
        let request = get_global_account_data::v3::Request::new(me.to_owned(), TYPE.into());
        let mut list: ContactsEventContent = match self.client.send(request).await {
            Ok(response) => response.account_data.deserialize_as_unchecked().map_err(error::unexpected)?,
            Err(error) if error.client_api_error_kind() == Some(&ErrorKind::NotFound) => {
                ContactsEventContent::default()
            }
            Err(error) => return Err(error::http(error)),
        };
        if list.update(user, saved)? {
            self.client.account().set_account_data(list).await.map_err(error::sdk)?;
        } else {
            list.publish(self);
        }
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
