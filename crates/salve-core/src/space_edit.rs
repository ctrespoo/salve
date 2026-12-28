//! Manage existing Space links. A move never recreates a room or changes
//! its join rule, encryption, history visibility, members or power levels.
use crate::{
    error::{self, Result},
    session::Session,
    spaces::{self, Child},
};
use matrix_sdk::{
    Room, RoomState,
    ruma::{
        RoomId as MatrixRoomId,
        api::{client::state::get_state_event_for_key, error::ErrorKind},
        events::StateEventType,
    },
};
use salve_api::{Failure, FailureKind, Outcome, RoomId, SpaceChange};
use serde_json::{Value, json};
use std::cell::Cell;

struct Editing<'a>(&'a Cell<bool>);

impl Drop for Editing<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

fn changed() -> Failure {
    Failure::new(FailureKind::SpaceChanged, "Space hierarchy changed or the operation is stale")
}

fn denied() -> Failure {
    Failure::new(FailureKind::PermissionDenied, "Cannot edit these Space links")
}

fn linked(content: &Value) -> bool {
    content["via"].as_array().is_some_and(|routes| {
        !routes.is_empty()
            && routes.iter().all(|route| {
                route.as_str().is_some_and(|s| <&matrix_sdk::ruma::ServerName>::try_from(s).is_ok())
            })
    })
}

async fn read_link(parent: &Room, kind: StateEventType, key: &MatrixRoomId) -> Result<Value> {
    let request =
        get_state_event_for_key::v3::Request::new(parent.room_id().to_owned(), kind, key.to_string());
    match parent.client().send(request).await {
        Ok(response) => {
            let value: Value =
                serde_json::from_str(response.into_content().json().get()).map_err(error::unexpected)?;
            value.is_object().then_some(value).ok_or_else(changed)
        }
        Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => Ok(json!({})),
        Err(e) => Err(error::http(e)),
    }
}

async fn child_link(parent: &Room, child: &MatrixRoomId) -> Result<Value> {
    let content = read_link(parent, StateEventType::SpaceChild, child).await?;
    if !linked(&content) {
        return Err(changed());
    }
    Ok(content)
}

async fn write_link(room: &Room, kind: StateEventType, key: &MatrixRoomId, content: Value) -> Result<()> {
    room.send_state_event_raw(&kind.to_string(), key.as_str(), content).await.map_err(error::sdk)?;
    Ok(())
}

impl Session {
    pub(crate) async fn editable_space(&self, id: &RoomId) -> Result<Room> {
        let room = self.room(id)?;
        if room.state() != RoomState::Joined
            || !room.is_space()
            || !room
                .power_levels_or_default()
                .await
                .user_can_send_state(self.own_user()?, StateEventType::SpaceChild)
        {
            return Err(denied());
        }
        Ok(room)
    }

    /// A category selected before a sync must still belong to this community.
    pub(crate) async fn category_in(&self, root: &Room, category: Option<&RoomId>) -> Result<Room> {
        let Some(category) = category else { return Ok(root.clone()) };
        let parent = self.editable_space(category).await?;
        if parent.room_id() == root.room_id() {
            return Err(changed());
        }
        child_link(root, parent.room_id()).await?;
        Ok(parent)
    }

    pub(crate) async fn organize_space(&self, community: &RoomId, change: SpaceChange) -> Result<Outcome> {
        if self.organizing.replace(true) {
            return Err(changed());
        }
        let _editing = Editing(&self.organizing);
        let root = self.editable_space(community).await?;
        let result = match change {
            SpaceChange::PlaceBefore { category, later, earlier } => {
                let parent = self.category_in(&root, category.as_ref()).await?;
                place_before(&parent, &later, &earlier).await
            }
            SpaceChange::MoveChannel { channel, from, to } => {
                let item = self.room(&channel)?;
                if item.state() != RoomState::Joined
                    || item.is_space()
                    || !item
                        .power_levels_or_default()
                        .await
                        .user_can_send_state(self.own_user()?, StateEventType::SpaceParent)
                {
                    return Err(denied());
                }
                let source = self.category_in(&root, from.as_ref()).await?;
                let target = self.category_in(&root, to.as_ref()).await?;
                if source.room_id() == target.room_id() {
                    return Err(changed());
                }
                self.move_channel(&item, &source, &target).await
            }
        };
        let _ = self.rooms_dirty.unbounded_send(None);
        result.map(|()| Outcome::Done)
    }

    async fn move_channel(&self, channel: &Room, source: &Room, target: &Room) -> Result<()> {
        use StateEventType::{SpaceChild, SpaceParent};
        let id = channel.room_id();
        let child = child_link(source, id).await?;
        let old_parent = read_link(channel, SpaceParent, source.room_id()).await?;
        let existing = read_link(target, SpaceChild, id).await?;
        let backlink = read_link(channel, SpaceParent, target.room_id()).await?;
        // Preserve foreign metadata and routing hints. An already existing
        // destination can be a previous move interrupted after its first write.
        if linked(&existing) && existing != child {
            return Err(changed());
        }
        let mut new_parent = old_parent.clone();
        new_parent["via"] = json!([self.own_user()?.server_name()]);
        if linked(&backlink) && linked(&old_parent) && new_parent != backlink {
            return Err(changed());
        }
        if !linked(&existing) {
            write_link(target, SpaceChild, id, child.clone()).await?;
        }

        // Matrix writes these four relations separately. Interruption can leave
        // both links visible. Retry resumes from there without hiding the channel.
        let finish = async {
            if !linked(&backlink) {
                write_link(channel, SpaceParent, target.room_id(), new_parent).await?;
            }
            if child_link(target, id).await? != child
                || !linked(&read_link(channel, SpaceParent, target.room_id()).await?)
            {
                return Err(changed());
            }
            if linked(&old_parent) {
                if read_link(channel, SpaceParent, source.room_id()).await? != old_parent {
                    return Err(changed());
                }
                write_link(channel, SpaceParent, source.room_id(), json!({})).await?;
            }
            if child_link(source, id).await? != child {
                return Err(changed());
            }
            write_link(source, SpaceChild, id, json!({})).await
        };
        finish.await.map_err(|error| Failure::new(FailureKind::SpaceMoveIncomplete, error.to_string()))
    }
}

// Find a printable ASCII string strictly between two order keys. Matrix
// allows up to 50 bytes. Keep room for a suffix when inserting repeatedly.
fn between(lower: Option<&str>, upper: Option<&str>) -> Option<String> {
    let low = lower.unwrap_or_default();
    if !low.is_ascii() || upper.is_some_and(|high| !high.is_ascii() || low >= high) {
        return None;
    }
    let high = upper.map(str::as_bytes);
    let mut prefix = String::new();
    let mut bounded = true;
    for i in 0..50 {
        let left = low.as_bytes().get(i).copied();
        let right = if bounded { high.and_then(|v| v.get(i)).copied() } else { None };
        if bounded && high.is_some() && right.is_none() {
            return None;
        }
        let a = left.unwrap_or(31);
        let b = right.unwrap_or(127);
        if b > a + 1 {
            prefix.push(char::from(a + (b - a) / 2));
            return Some(prefix);
        }
        prefix.push(char::from(a.max(32)));
        if left.is_none() && upper.is_none_or(|v| prefix.as_str() < v) {
            return Some(prefix);
        }
        if a < b && left.is_some() {
            bounded = false;
        }
    }
    None
}

async fn current_link(parent: &Room, child: &Child) -> Result<Value> {
    let content = child_link(parent, &child.id).await?;
    let order =
        content["order"].as_str().filter(|v| v.len() <= 50 && v.bytes().all(|b| (32..=126).contains(&b)));
    if order != child.order.as_deref() || content["via"] != json!(child.via) {
        return Err(changed());
    }
    Ok(content)
}

async fn place_before(parent: &Room, later: &RoomId, earlier: &RoomId) -> Result<()> {
    let children = spaces::local_children(parent).await;
    let find =
        |id: &RoomId| children.iter().position(|item| item.id.as_str() == id.as_str()).ok_or_else(changed);
    let index = find(earlier)?;
    let moving = find(later)?;
    if moving <= index {
        return Err(changed());
    }
    let mut content = current_link(parent, &children[moving]).await?;
    current_link(parent, &children[index]).await?;
    // A normal move changes one event. For older Spaces with no order keys
    // or tied keys, assign the affected predecessors stable positions first.
    let upper = children[index].order.as_deref();
    let mut start = index;
    let slot = loop {
        let prev = start.checked_sub(1).map(|i| &children[i]);
        if prev.is_none_or(|item| item.order.is_some())
            && let Some(key) = between(prev.and_then(|item| item.order.as_deref()), upper)
            && (start == index || key.len() <= 40 && upper.is_none_or(|v| !v.starts_with(&key)))
        {
            if let Some(prev) = prev {
                current_link(parent, prev).await?;
            }
            break key;
        }
        start = start.checked_sub(1).ok_or_else(changed)?;
    };
    let key = |n: usize| if start == index { slot.clone() } else { format!("{slot}{n:010}") };
    for (i, item) in children[start..index].iter().enumerate() {
        let mut link = current_link(parent, item).await?;
        link["order"] = key(i).into();
        write_link(parent, StateEventType::SpaceChild, &item.id, link).await?;
    }
    content["order"] = key(index - start).into();
    write_link(parent, StateEventType::SpaceChild, &children[moving].id, content).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_is_strict_and_bounded() {
        for (lower, upper) in [
            (None, None),
            (None, Some("000123")),
            (None, Some("  A")),
            (Some("39"), Some("4")),
            (Some("abc"), Some("abc  X")),
            (Some("abc"), Some("abd")),
            (Some("0000000001"), Some("0000000002")),
            (Some("~"), None),
        ] {
            let key = between(lower, upper).unwrap();
            assert!(lower.is_none_or(|low| low < key.as_str()));
            assert!(upper.is_none_or(|high| key.as_str() < high));
            assert!(key.len() <= 50 && key.bytes().all(|v| (32..=126).contains(&v)));
        }
        for (lower, upper) in [(None, Some(" ")), (Some("x"), Some("x ")), (Some("B"), Some("A"))] {
            assert_eq!(between(lower, upper), None);
        }
        assert!(between(Some(&"~".repeat(50)), None).is_none());
    }
}
