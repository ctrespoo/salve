//! Typing updates do not move chats, open timelines or reset unread counters.

use super::*;

// The SDK requests four seconds and permits renewal after three seconds.
const RENEW_MS: i64 = 3200;
const IDLE_MS: i64 = 4000;
// Other clients may request longer timeouts and servers need only emit changes.
// Drop stale state even if the server misses a stop during a disconnection.
const STALE_MS: i64 = 45_000;

#[derive(Default)]
pub(super) struct Typing {
    outgoing: Option<Outgoing>,
    incoming: HashMap<RoomId, Incoming>,
}

struct Outgoing {
    renew: i64,
    idle: i64,
}

struct Incoming {
    people: Arc<[Person]>,
    until: i64,
}

impl Typing {
    pub(super) fn touch(&mut self, now: i64) -> bool {
        let next = self.outgoing.get_or_insert(Outgoing { renew: now, idle: now });
        next.idle = now + IDLE_MS;
        if now < next.renew {
            return false;
        }
        next.renew = now + RENEW_MS;
        true
    }

    pub(super) fn idle(&self, now: i64) -> bool {
        self.outgoing.as_ref().is_some_and(|state| now >= state.idle)
    }

    pub(super) fn stop(&mut self) -> bool {
        self.outgoing.take().is_some()
    }

    pub(super) fn update(&mut self, room: RoomId, people: Arc<[Person]>, now: i64) {
        if people.is_empty() {
            self.incoming.remove(&room);
        } else {
            self.incoming.insert(room, Incoming { people, until: now + STALE_MS });
        }
    }

    pub(super) fn expire(&mut self, now: i64) -> bool {
        let n = self.incoming.len();
        self.incoming.retain(|_, entry| entry.until > now);
        self.incoming.len() != n
    }

    fn visible<'a>(&'a self, room: &RoomId, ignored: &'a [Person]) -> impl Iterator<Item = &'a Person> {
        self.incoming
            .get(room)
            .into_iter()
            .flat_map(|entry| entry.people.iter())
            .filter(|p| !ignored.iter().any(|other| other.id == p.id))
    }
}

impl Salve {
    pub(super) fn typing_label(&self, room: &Room, compact: bool) -> Option<String> {
        if room.membership != Membership::Joined || room.kind.is_notes() {
            return None;
        }
        let mut people = self.writing.visible(&room.id, &self.desk.ignored);
        let first = people.next()?;
        let second = people.next();
        if compact
            && (matches!(room.kind, RoomKind::Direct { .. })
                || second.is_some()
                || first_name(first).chars().count() > 8)
        {
            return Some(self.t.typing_short.to_owned());
        }
        Some(match (second, people.next()) {
            (None, _) => self.t.typing.replace("{}", first_name(first)),
            (Some(other), None) => {
                self.t.typing_pair.replace("{other}", first_name(other)).replacen("{}", first_name(first), 1)
            }
            (Some(_), Some(_)) => self.t.typing_group.to_owned(),
        })
    }
}

fn first_name(person: &Person) -> &str {
    person.name.split_whitespace().next().unwrap_or(person.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_input_renews_without_announcing_every_key() {
        let mut activity = Typing::default();
        assert!(activity.touch(0));
        assert!(!activity.touch(100));
        assert!(!activity.touch(3000));
        assert!(activity.touch(3300));
        assert!(!activity.idle(7300 - 1));
        assert!(activity.idle(7300));
        assert!(activity.stop());
        assert!(!activity.stop());
        assert!(activity.touch(7301));
    }

    #[test]
    fn stopped_ignored_and_expired_activity_disappears() {
        let room = RoomId::new("room");
        let person = Person { id: UserId::new("@ana:example.org"), name: "Ana".into(), avatar: None };
        let people: Arc<[Person]> = [person].into();
        let mut state = Typing::default();
        state.update(room.clone(), Arc::clone(&people), 0);
        assert_eq!(state.visible(&room, &[]).count(), 1);
        assert_eq!(state.visible(&room, &people).count(), 0);
        state.update(room.clone(), Arc::default(), 1);
        assert_eq!(state.visible(&room, &[]).count(), 0);
        state.update(room.clone(), people, 2);
        assert!(!state.expire(STALE_MS));
        assert!(state.expire(STALE_MS + 2));
        assert_eq!(state.visible(&room, &[]).count(), 0);
    }
}
