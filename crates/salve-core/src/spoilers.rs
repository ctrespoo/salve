//! Matrix spoiler messages. No secondary media upload, even in encrypted
//! rooms. Plain-text clients get the visible parts and a placeholder.
use matrix_sdk::ruma::{
    events::room::message::{FormattedBody, MessageType, TextMessageEventContent},
    html::{Html, NodeRef},
};
use pulldown_cmark::{Event, Options, Parser, html::push_html};
use salve_api::spoiler;

pub(super) fn html(text: &str, link: impl Fn(&str) -> String) -> String {
    let mut html = String::with_capacity(text.len());
    let mut end = 0;
    for span in spoiler::ranges(text) {
        fragment(&mut html, &link(&text[end..span.start]));
        html.push_str("<span data-mx-spoiler=\"\">");
        fragment(&mut html, &text[span.start + 2..span.end - 2]);
        html.push_str("</span>");
        end = span.end;
    }
    fragment(&mut html, &link(&text[end..]));
    html
}

/// Keep separating whitespace across span boundaries. Escape raw HTML so
/// text pasted into the composer cannot end the disclosure early.
fn fragment(out: &mut String, part: &str) {
    fn spaces(out: &mut String, text: &str) {
        for ch in text.chars() {
            match ch {
                '\n' => out.push_str("<br>"),
                '\r' => {}
                _ => out.push(' '),
            }
        }
    }
    let body = part.trim();
    let start = part.len() - part.trim_start().len();
    spaces(out, &part[..start]);
    if body.is_empty() {
        return;
    }
    let parsed = Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH).map(|event| match event {
        Event::SoftBreak => Event::HardBreak,
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        other => other,
    });
    let mut html = String::new();
    push_html(&mut html, parsed);
    let html = html.trim_end();
    let inner = html.strip_prefix("<p>").and_then(|s| s.strip_suffix("</p>")).unwrap_or(html);
    out.push_str(inner);
    spaces(out, &part[start + body.len()..]);
}

pub(super) fn caption(text: &str) -> TextMessageEventContent {
    match spoiler::display(text, false) {
        std::borrow::Cow::Borrowed(_) => TextMessageEventContent::plain(text),
        std::borrow::Cow::Owned(fallback) => {
            TextMessageEventContent::html(fallback, html(text, str::to_owned))
        }
    }
}

pub(super) fn caption_html(kind: &MessageType) -> Option<&FormattedBody> {
    match kind {
        MessageType::Image(v) => v.formatted_caption(),
        MessageType::Video(v) => v.formatted_caption(),
        MessageType::File(v) => v.formatted_caption(),
        MessageType::Audio(v) => v.formatted_caption(),
        _ => None,
    }
}

pub(super) fn source(text: String) -> std::sync::Arc<str> {
    if spoiler::ranges(&text).next().is_some() {
        text.into()
    } else {
        // For unusual nesting, preserve the disclosure when editing.
        format!("||{text}||").into()
    }
}

/// Hide nested spoiler spans before taking text from code blocks or links.
/// Some other clients include spoilers verbatim in the fallback body, so
/// never use that fallback for previews of a known spoiler message.
pub(super) fn preview(kind: &MessageType) -> Option<String> {
    let formatted = match kind {
        MessageType::Text(v) => v.formatted.as_ref(),
        MessageType::Notice(v) => v.formatted.as_ref(),
        MessageType::Emote(v) => v.formatted.as_ref(),
        _ => caption_html(kind),
    }?;
    let html = &formatted.body;
    const MARKER: &[u8] = b"data-mx-spoiler";
    if formatted.format.as_str() != "org.matrix.custom.html"
        || !html.as_bytes().windows(MARKER.len()).any(|s| s.eq_ignore_ascii_case(MARKER))
    {
        return None;
    }
    if html.matches('<').count() > crate::formatted::TAGS {
        return Some("[Spoiler]".to_owned());
    }
    let parsed = Html::parse(html);
    let mut pending: Vec<NodeRef> = parsed.children().collect();
    pending.reverse();
    let mut out = String::new();
    let mut found = false;
    while let Some(node) = pending.pop() {
        if let Some(text) = node.as_text() {
            out.push_str(&text.borrow());
            continue;
        }
        let Some(element) = node.as_element() else { continue };
        match &*element.name.local {
            "mx-reply" => continue,
            "span" if element.attrs.borrow().iter().any(|attr| &*attr.name.local == "data-mx-spoiler") => {
                out.push_str("[Spoiler]");
                found = true;
                continue;
            }
            "p" | "br" | "div" | "li" if !out.is_empty() => out.push('\n'),
            _ => {}
        }
        let start = pending.len();
        pending.extend(node.children());
        pending[start..].reverse();
    }
    found.then(|| out.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatted::{self, Names, Style};

    #[test]
    fn surrounding_markdown_pasted_tags_and_multiple_hidden_phrases() {
        let body = "**Final** ||Lia & Bia|| e ||</span>nada||.";
        let rendered = html(body, str::to_owned);
        assert!(rendered.contains("<strong>Final</strong> <span data-mx-spoiler=\"\">Lia &amp; Bia</span>"));
        assert_eq!(rendered.matches("</span>").count(), 2);
        let content = MessageType::text_html("unsafe fallback", rendered);
        assert_eq!(preview(&content).as_deref(), Some("Final [Spoiler] e [Spoiler]."));
        let source = formatted::text(&content, Style::Markdown, &Names::new()).unwrap();
        assert!(source.contains("||Lia & Bia||"));
        assert_eq!(formatted::text(&content, Style::Plain, &Names::new()), preview(&content));
    }

    #[test]
    fn neither_nested_code_nor_untrusted_plaintext_leaks_into_a_preview() {
        let content = MessageType::text_html(
            "secret",
            "<mx-reply>quote</mx-reply>See <code><SPAN DATA-MX-SPOILER='final'><b>secret</b></SPAN></code> now",
        );
        assert_eq!(preview(&content).as_deref(), Some("See [Spoiler] now"));
        let plain = MessageType::text_html("data-mx-spoiler", "<code>data-mx-spoiler</code>");
        assert!(preview(&plain).is_none());
    }
}
