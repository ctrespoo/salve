use super::*;

fn decode(part: &str) -> Option<String> {
    let mut bytes = part.bytes();
    let mut out = Vec::with_capacity(part.len());
    while let Some(b) = bytes.next() {
        let b = if b == b'%' {
            let mut digit = || char::from(bytes.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            b
        };
        if b.is_ascii_control() || b.is_ascii_whitespace() {
            return None;
        }
        out.push(b)
    }
    String::from_utf8(out).ok()
}

pub(super) fn message_link(url: &str) -> Option<(RoomId, EventId)> {
    let url = url.trim();
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let path = url.split('?').next()?;
    let (room, event) = if let Some(path) =
        path.strip_prefix("https://matrix.to/#/").or_else(|| path.strip_prefix("http://matrix.to/#/"))
    {
        let (room, event) = path.split_once('/')?;
        (decode(room)?, decode(event)?)
    } else {
        let (room, event) = path.strip_prefix("matrix:roomid/")?.split_once("/e/")?;
        (format!("!{}", decode(room)?), format!("${}", decode(event)?))
    };
    if !room.starts_with('!')
        || room.len() < 2
        || room.contains('/')
        || !event.starts_with('$')
        || event.len() < 2
    {
        return None;
    }
    Some((RoomId::new(room), EventId::new(event)))
}

impl Salve {
    pub(super) fn visit_link(&mut self, url: &str, w: &mut Window, cx: &mut Cx) -> bool {
        let Some((room, event)) = message_link(url) else { return false };
        if !self.room(&room).is_some_and(|r| r.membership == Membership::Joined) {
            return false;
        }
        self.choose_destination(room, w, cx);
        self.jump(event);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matrix_permalinks() {
        for url in [
            "https://matrix.to/#/!cafe:test/$bolo",
            "https://matrix.to/#/%21cafe%3Atest/%24bolo?via=test",
            "matrix:roomid/cafe:test/e/bolo",
        ] {
            assert_eq!(message_link(url), Some((RoomId::new("!cafe:test"), EventId::new("$bolo"))))
        }
        for url in [
            "https://matrix.to.evil/#/!x/$y",
            "https://matrix.to/#/!x",
            "https://matrix.to/#/!x/$y%0A",
            "https://matrix.to/#/!x/$y?via=test comentário",
            "https://matrix.to/#/!x/$%xy",
            "https://matrix.to/#/@x:test/$y",
        ] {
            assert_eq!(message_link(url), None)
        }
    }
}
