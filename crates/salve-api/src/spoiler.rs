//! Spoiler delimiters in the composer. Matrix messages use HTML instead.
use std::{borrow::Cow, ops::Range};

/// Find complete pairs of double bars outside code spans and backslash
/// escapes. Ranges include the delimiters and always end on UTF-8 boundaries.
pub fn ranges(input: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = input.as_bytes();
    let mut pos = if input.contains("||") { 0 } else { bytes.len() };
    std::iter::from_fn(move || {
        let mut start: Option<usize> = None;
        let mut code = 0;
        while pos < bytes.len() {
            let at = pos;
            pos += 1;
            match bytes[at] {
                b'\\' if code == 0 => pos += 1,
                b'`' => {
                    while bytes.get(pos) == Some(&b'`') {
                        pos += 1;
                    }
                    if code == pos - at {
                        code = 0;
                    } else if code == 0 && opens_code(input, at..pos) {
                        code = pos - at;
                    }
                }
                b'|' if code == 0 && bytes.get(pos) == Some(&b'|') => {
                    pos += 1;
                    if let Some(begin) = start.take() {
                        if !input[begin + 2..at].trim().is_empty() {
                            return Some(begin..pos);
                        }
                    } else {
                        start = Some(at);
                    }
                }
                _ => {}
            }
        }
        None
    })
}

/// Markdown reads a backtick run as literal text unless an equal run closes it in the same paragraph. A
/// code fence at the start of a line stays open without one.
fn opens_code(input: &str, run: Range<usize>) -> bool {
    let len = run.len();
    let paragraph = input[run.end..].split("\n\n").next().unwrap_or_default();
    paragraph.split(|c| c != '`').any(|other| other.len() == len)
        || len >= 3 && input[..run.start].rsplit('\n').next().is_some_and(|line| line.trim().is_empty())
}

/// Return the notification-safe text, or strip the delimiters for a reader
/// who explicitly asked to see the hidden parts. No copy for ordinary text.
pub fn display(text: &str, reveal: bool) -> Cow<'_, str> {
    let mut out = String::new();
    let mut end = 0;
    for span in ranges(text) {
        out.push_str(&text[end..span.start]);
        out.push_str(if reveal { &text[span.start + 2..span.end - 2] } else { "[Spoiler]" });
        end = span.end;
    }
    if end == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[end..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_unicode_multiline_escapes_and_code() {
        let text = "Olá! ||🌿\nLia|| e ||vitória||.";
        assert_eq!(display(text, false), "Olá! [Spoiler] e [Spoiler].");
        assert_eq!(display(text, true), "Olá! 🌿\nLia e vitória.");
        for plain in
            ["||", "||||", "|| ||", "aba | grupo", "||incomplete", "`a || b || c`", "\\||sem segredo||"]
        {
            assert!(matches!(display(plain, false), Cow::Borrowed(_)), "{plain}");
        }
        assert_eq!(display("`||plain||` ||`x || y`||", false), "`||plain||` [Spoiler]");
    }

    #[test]
    fn an_unmatched_backtick_does_not_reveal_spoilers() {
        assert_eq!(display("d`Avila knows: ||he dies at the end||", false), "d`Avila knows: [Spoiler]");
        assert_eq!(display("||the villain is the `butler||", false), "[Spoiler]");
        assert_eq!(display("one `\n\n||hidden|| two `", false), "one `\n\n[Spoiler] two `");
        assert!(matches!(display("```\n||code||", false), Cow::Borrowed(_)));
    }
}
