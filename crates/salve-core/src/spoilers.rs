//! Matrix spoiler messages. No secondary media upload, even in encrypted
//! rooms. Plain-text clients get the visible parts and a placeholder.
use matrix_sdk::ruma::{
    events::room::message::{FormattedBody, MessageType, TextMessageEventContent},
    html::{Html, NodeRef},
};
use pulldown_cmark::{Event, Options, Parser, html::push_html};
use salve_api::spoiler;

pub(super) fn html(text: &str, link: impl Fn(&str) -> String) -> String {
    // Parse the message once, so the words around a spoiler keep their place in the line. Meanwhile each
    // spoiler is a token made of punctuation, like its bars. Its ends differ, so none can form between two.
    let mut source = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut end = 0;
    for span in spoiler::ranges(text) {
        let token = format!("\u{2e00}{}\u{2e01}", spans.len());
        source.push_str(&text[end..span.start]);
        source.push_str(&token);
        spans.push((token, hide(&text[span.start + 2..span.end - 2])));
        end = span.end;
    }
    source.push_str(&text[end..]);
    let parsed = render(&link(&source));
    let mut parsed = without_wrapper(&parsed).to_owned();
    // A block tag closes an open paragraph, and the span with it, which would show the hidden words.
    let blocks = ["<p>", "<ul>", "<ol", "<h", "<pre>", "<blockquote>"];
    if spans.iter().any(|(_, span)| blocks.iter().any(|tag| span.contains(tag))) {
        parsed = parsed.replace("<p>", "<div>").replace("</p>", "</div>");
    }
    let mut html = String::with_capacity(parsed.len());
    for piece in parsed.split_inclusive('>') {
        // A token inside a tag, such as a link title, stays: a span cannot live in an attribute.
        let (words, tag) = piece.split_at(piece.find('<').unwrap_or(piece.len()));
        let mut words = words.to_owned();
        for (token, span) in &spans {
            words = words.replace(token, span);
        }
        html.push_str(&words);
        html.push_str(tag);
    }
    html
}

/// One spoiler with its surrounding whitespace. Paragraphs become line breaks so it stays a single span.
fn hide(part: &str) -> String {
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
    let mut out = String::from("<span data-mx-spoiler=\"\">");
    spaces(&mut out, &part[..start]);
    out.push_str(without_wrapper(&render(body).replace("</p>\n<p>", "<br />\n<br />\n")));
    spaces(&mut out, &part[start + body.len()..]);
    out.push_str("</span>");
    out
}

/// Keep line breaks and escape raw HTML, so pasted text cannot end a disclosure early.
fn render(markdown: &str) -> String {
    let parsed = Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH).map(|event| match event {
        Event::SoftBreak => Event::HardBreak,
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        other => other,
    });
    let mut html = String::new();
    push_html(&mut html, parsed);
    html.truncate(html.trim_end().len());
    html
}

/// Drop the wrapper of a lone paragraph.
fn without_wrapper(html: &str) -> &str {
    html.strip_prefix("<p>")
        .and_then(|rest| rest.strip_suffix("</p>"))
        .filter(|inner| !inner.contains("<p>"))
        .unwrap_or(html)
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
            let text = text.borrow();
            // The newline written after `<br />` would double the break.
            let text = if out.ends_with('\n') { text.strip_prefix('\n').unwrap_or(&text) } else { &text };
            out.push_str(text);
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
        let body = "**Final** ||Lia & Bia|| and ||</span>nothing||.";
        let rendered = html(body, str::to_owned);
        assert!(rendered.contains("<strong>Final</strong> <span data-mx-spoiler=\"\">Lia &amp; Bia</span>"));
        assert_eq!(rendered.matches("</span>").count(), 2);
        let content = MessageType::text_html("unsafe fallback", rendered);
        assert_eq!(preview(&content).as_deref(), Some("Final [Spoiler] and [Spoiler]."));
        let source = formatted::text(&content, Style::Markdown, &Names::new()).unwrap();
        assert!(source.contains("||Lia & Bia||"));
        assert_eq!(formatted::text(&content, Style::Plain, &Names::new()), preview(&content));
    }

    #[test]
    fn a_spoiler_keeps_its_place_in_the_line() {
        for (body, expected) in [
            ("||Lia|| - 10 points", r#"<span data-mx-spoiler="">Lia</span> - 10 points"#),
            ("**a ||b|| c**", r#"<strong>a <span data-mx-spoiler="">b</span> c</strong>"#),
            ("Hi\n\nend ||x||", "<p>Hi</p>\n<p>end <span data-mx-spoiler=\"\">x</span></p>"),
            ("||a\n\nb||", "<span data-mx-spoiler=\"\">a<br />\n<br />\nb</span>"),
            // The digit between two spoilers must not read as a third token.
            (
                "||x|| ||a||0||b||",
                r#"<span data-mx-spoiler="">x</span> <span data-mx-spoiler="">a</span>0<span data-mx-spoiler="">b</span>"#,
            ),
        ] {
            assert_eq!(html(body, str::to_owned), expected, "{body}");
        }
        // A span inside an attribute would spill the hidden words into the message.
        assert!(!html(r#"[a](https://x.y "||secret||")"#, str::to_owned).contains("secret"));
    }

    #[test]
    fn a_hidden_block_cannot_escape_its_spoiler() {
        for hidden in ["1984. secret", "- secret", "# secret", "> secret", "```\nsecret\n```"] {
            let rendered = html(&format!("intro\n\n||{hidden}||"), str::to_owned);
            let content = MessageType::text_html("fallback", rendered);
            assert_eq!(preview(&content).as_deref(), Some("intro\n\n[Spoiler]"), "{hidden}");
        }
    }

    #[test]
    fn a_collapsed_preview_keeps_single_line_breaks() {
        let rendered = html("one\ntwo ||x||", str::to_owned);
        let content = MessageType::text_html("fallback", rendered);
        assert_eq!(preview(&content).as_deref(), Some("one\ntwo [Spoiler]"));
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
