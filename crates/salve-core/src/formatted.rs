//! `formatted_body` recebido vira o Markdown que a interface desenha. O `body` continua valendo
//! quando o HTML é só ele mesmo renderizado: assim quem escreveu edita o que digitou.

use matrix_sdk::ruma::{
    MatrixToUri, OwnedUserId,
    events::room::message::{MessageType, TextMessageEventContent},
    html::{ElementData, Html, NodeData, NodeRef},
    matrix_uri::MatrixId,
};
use std::collections::HashMap;

/// Nomes de quem os links citam pelo identificador em vez do nome.
pub(crate) type Names = HashMap<OwnedUserId, String>;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Style {
    Markdown,
    /// Para prévias e resultados de busca, que não desenham Markdown.
    Plain,
}

/// Texto de uma mensagem de texto; `None` para os outros tipos.
pub(crate) fn text(kind: &MessageType, style: Style, names: &Names) -> Option<String> {
    let (body, formatted) = match kind {
        MessageType::Text(text) => (&text.body, &text.formatted),
        MessageType::Notice(text) => (&text.body, &text.formatted),
        MessageType::Emote(text) => (&text.body, &text.formatted),
        _ => return None,
    };
    let body = without_quote(body);
    let html = formatted.as_ref().filter(|formatted| formatted.format.as_str() == "org.matrix.custom.html");
    let text = html.and_then(|html| rich(body, &html.body, style, names));
    let text = text.unwrap_or_else(|| body.to_owned());
    Some(match kind {
        MessageType::Emote(_) => format!("* {text}"),
        _ => text,
    })
}

/// Respostas de clientes antigos repetem a mensagem citada no começo do texto.
pub(crate) fn without_quote(body: &str) -> &str {
    if body.starts_with("> <") { body.split_once("\n\n").map_or(body, |(_, rest)| rest) } else { body }
}

/// Marcas demais em um HTML: ele é ignorado. A árvore é destruída com recursão e um aninhamento
/// hostil estouraria a pilha.
const TAGS: usize = 2_000;

/// O HTML convertido, se ele diz algo que o `body` não diz.
fn rich(body: &str, html: &str, style: Style, names: &Names) -> Option<String> {
    if html.matches('<').count() > TAGS {
        return None;
    }
    let markdown = convert(html, Style::Markdown, names);
    let own = match TextMessageEventContent::markdown(body).formatted {
        Some(formatted) => convert(&formatted.body, Style::Markdown, names),
        None => body.lines().map(|line| escape(line, true)).collect::<Vec<_>>().join("\n"),
    };
    if markdown.is_empty() || markdown == own.trim() {
        return None;
    }
    Some(match style {
        Style::Markdown => markdown,
        Style::Plain => convert(html, Style::Plain, names),
    })
}

fn convert(html: &str, style: Style, names: &Names) -> String {
    let html = Html::parse(html);
    let mut writer = Writer { style, names, out: String::new() };
    for node in html.children() {
        writer.node(&node, 0);
    }
    writer.out.trim().to_owned()
}

/// Protege o que o Markdown leria como marcação. Endereços ficam como estão.
fn escape(text: &str, line_start: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, word) in text.split_inclusive(' ').enumerate() {
        if word.starts_with("http://") || word.starts_with("https://") {
            out.push_str(word);
            continue;
        }
        let mut previous = ' ';
        let mut characters = word.chars().peekable();
        let ordered = word.trim_end().strip_suffix(['.', ')']);
        let numbered = ordered.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        while let Some(character) = characters.next() {
            let next = characters.peek().copied().unwrap_or(' ');
            let inside = previous.is_alphanumeric() && next.is_alphanumeric();
            let first = line_start && index == 0 && previous == ' ';
            let marks = match character {
                '\\' | '`' | '*' | '[' | ']' | '<' => true,
                '_' | '~' => !inside,
                '#' | '>' | '+' | '-' => first,
                '.' | ')' => line_start && index == 0 && numbered && next == ' ',
                _ => false,
            };
            if marks {
                out.push('\\');
            }
            out.push(character);
            previous = character;
        }
    }
    out
}

fn attribute(element: &ElementData, name: &str) -> Option<String> {
    let attrs = element.attrs.borrow();
    attrs.iter().find(|attr| &*attr.name.local == name).map(|attr| attr.value.to_string())
}

/// Todo o texto de um trecho, sem marcação.
/// Sem recursão: é o que resta para o trecho fundo demais.
fn raw_text(node: &NodeRef) -> String {
    let mut out = String::new();
    let mut pending = vec![node.clone()];
    while let Some(node) = pending.pop() {
        match node.data() {
            NodeData::Text(text) => out.push_str(&text.borrow()),
            NodeData::Element(element) if &*element.name.local == "br" => out.push('\n'),
            _ => {
                let children: Vec<NodeRef> = node.children().collect();
                pending.extend(children.into_iter().rev());
            }
        }
    }
    out
}

/// Aninhamento máximo: um HTML hostil não pode estourar a pilha.
const DEPTH: usize = 32;

struct Writer<'a> {
    style: Style,
    names: &'a Names,
    out: String,
}

impl Writer<'_> {
    fn markdown(&self) -> bool {
        self.style == Style::Markdown
    }

    /// O que os filhos escrevem, à parte.
    fn inner(&self, node: &NodeRef, depth: usize) -> String {
        let mut writer = Writer { style: self.style, names: self.names, out: String::new() };
        for child in node.children() {
            writer.node(&child, depth);
        }
        writer.out
    }

    /// Separa um bloco do que veio antes.
    fn gap(&mut self) {
        self.out.truncate(self.out.trim_end().len());
        if !self.out.is_empty() {
            self.out.push_str(if self.markdown() { "\n\n" } else { "\n" });
        }
    }

    fn block(&mut self, text: &str) {
        self.gap();
        self.out.push_str(text);
        self.gap();
    }

    /// Ênfase: os espaços ficam fora das marcas, senão o Markdown não as reconhece.
    fn wrap(&mut self, mark: &str, text: &str) {
        let inner = text.trim();
        if inner.is_empty() || !self.markdown() {
            self.out.push_str(text);
            return;
        }
        let start = text.len() - text.trim_start().len();
        self.out.push_str(&text[..start]);
        self.out.extend([mark, inner, mark]);
        self.out.push_str(&text[start + inner.len()..]);
    }

    fn node(&mut self, node: &NodeRef, depth: usize) {
        if let Some(text) = node.as_text() {
            let text = text.borrow().replace(['\n', '\r', '\t'], " ");
            let line_start = self.out.is_empty() || self.out.ends_with('\n');
            let text = if line_start { text.trim_start() } else { &text };
            match self.style {
                Style::Markdown => self.out.push_str(&escape(text, line_start)),
                Style::Plain => self.out.push_str(text),
            }
            return;
        }
        let Some(element) = node.as_element() else { return };
        if depth >= DEPTH {
            self.out.push_str(&raw_text(node));
            return;
        }
        let depth = depth + 1;
        match &*element.name.local {
            // A citação da resposta aparece à parte.
            "mx-reply" => {}
            "br" => {
                self.out.truncate(self.out.trim_end_matches(' ').len());
                self.out.push('\n');
            }
            "strong" | "b" => self.wrap("**", &self.inner(node, depth)),
            "em" | "i" => self.wrap("*", &self.inner(node, depth)),
            "del" | "s" | "strike" => self.wrap("~~", &self.inner(node, depth)),
            "code" if self.markdown() => {
                let code = raw_text(node);
                // Com crase dentro, o Markdown pede cerca maior e um espaço de folga.
                let (open, close) = if code.contains('`') { ("`` ", " ``") } else { ("`", "`") };
                self.out.extend([open, &code, close]);
            }
            "pre" => self.pre(node),
            "a" => self.link(node, element, depth),
            "img" => {
                let alt = attribute(element, "alt").or_else(|| attribute(element, "title"));
                self.out.push_str(&alt.unwrap_or_default());
            }
            "hr" => self.block("---"),
            name @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                let level = usize::from(name.as_bytes()[1] - b'0');
                let text = self.inner(node, depth);
                let marks = if self.markdown() { "#".repeat(level) + " " } else { String::new() };
                self.block(&format!("{marks}{}", text.trim()));
            }
            "blockquote" => {
                let text = self.inner(node, depth);
                let mark = if self.markdown() { "> " } else { "" };
                let quote: Vec<String> = text.trim().lines().map(|line| format!("{mark}{line}")).collect();
                self.block(&quote.join("\n"));
            }
            "ul" | "ol" => self.list(node, element, depth),
            "table" => self.table(node, depth),
            "p" | "div" | "details" | "summary" | "li" | "caption" => {
                let text = self.inner(node, depth);
                self.block(text.trim());
            }
            _ => {
                for child in node.children() {
                    self.node(&child, depth);
                }
            }
        }
    }

    fn pre(&mut self, node: &NodeRef) {
        let code = raw_text(node);
        let code = code.trim_end_matches('\n');
        if !self.markdown() {
            self.block(code);
            return;
        }
        let class = node.first_child().and_then(|child| attribute(child.as_element()?, "class"));
        let language = class.as_deref().and_then(|class| class.strip_prefix("language-")).unwrap_or("");
        let fence = if code.contains("```") { "~~~" } else { "```" };
        self.block(&format!("{fence}{language}\n{code}\n{fence}"));
    }

    fn link(&mut self, node: &NodeRef, element: &ElementData, depth: usize) {
        let label = self.inner(node, depth);
        let Some(address) = attribute(element, "href") else {
            self.out.push_str(&label);
            return;
        };
        let mention = MatrixToUri::parse(&address).ok().and_then(|uri| match uri.id() {
            MatrixId::User(user) => Some(user.clone()),
            _ => None,
        });
        if let Some(user) = mention {
            // O nome vai como está, sem escapes: é assim que as menções são reconhecidas.
            let label = raw_text(node);
            let label = label.trim().trim_start_matches('@');
            if label.is_empty() {
                return;
            }
            let by_id = user.as_str().strip_prefix('@') == Some(label);
            let name = if by_id { self.names.get(&user) } else { None };
            self.out.push('@');
            self.out.push_str(name.map_or(label, String::as_str));
            return;
        }
        let safe = ["http://", "https://", "matrix:", "mailto:"].iter().any(|s| address.starts_with(s))
            && !address.contains([' ', '(', ')', '<', '>']);
        let bare = raw_text(node).trim() == address;
        if bare {
            self.out.push_str(&address);
        } else if !safe {
            self.out.push_str(&label);
        } else if self.markdown() {
            self.out.push_str(&format!("[{}]({address})", label.trim()));
        } else {
            self.out.push_str(&label);
        }
    }

    fn list(&mut self, node: &NodeRef, element: &ElementData, depth: usize) {
        let ordered = &*element.name.local == "ol";
        let start = attribute(element, "start").and_then(|start| start.parse::<u32>().ok()).unwrap_or(1);
        let items = node
            .children()
            .filter(|child| child.as_element().is_some_and(|element| &*element.name.local == "li"));
        let mut lines = Vec::new();
        for (index, item) in items.enumerate() {
            let number = start.saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
            let marker = if ordered {
                format!("{number}. ")
            } else if self.markdown() {
                "- ".into()
            } else {
                "• ".into()
            };
            let text = self.inner(&item, depth).trim().replace("\n\n", "\n");
            let indent = format!("\n{}", " ".repeat(marker.chars().count()));
            lines.push(format!("{marker}{}", text.replace('\n', &indent)));
        }
        self.block(&lines.join("\n"));
    }

    fn table(&mut self, node: &NodeRef, depth: usize) {
        let mut rows = Vec::new();
        let mut pending = vec![node.clone()];
        while let Some(current) = pending.pop() {
            if current.as_element().is_some_and(|element| &*element.name.local == "tr") {
                let cells: Vec<String> = current
                    .children()
                    .filter(|child| child.as_element().is_some())
                    .map(|cell| self.inner(&cell, depth).trim().replace('\n', " ").replace('|', "\\|"))
                    .collect();
                rows.push(cells);
            } else {
                let children: Vec<NodeRef> = current.children().collect();
                pending.extend(children.into_iter().rev());
            }
        }
        let mut lines = Vec::new();
        for (index, cells) in rows.iter().enumerate() {
            lines.push(format!("| {} |", cells.join(" | ")));
            if index == 0 && self.markdown() {
                lines.push(format!("|{}", " --- |".repeat(cells.len())));
            }
        }
        self.block(&lines.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::owned_user_id;

    fn read(body: &str, html: &str) -> String {
        let kind = MessageType::text_html(body, html);
        let names = Names::from([(owned_user_id!("@ana:x"), "Ana".to_owned())]);
        text(&kind, Style::Markdown, &names).unwrap_or_default()
    }

    #[test]
    fn what_salve_sends_comes_back_as_typed() {
        for body in ["**oi** _tudo_", "- um\n- dois", "2 * 3 < 7 [x]", "`a_b` https://x.y/a_b", "a\nb"] {
            let kind = MessageType::text_markdown(body);
            assert_eq!(text(&kind, Style::Markdown, &Names::new()).as_deref(), Some(body));
        }
        let html = r#"oi <a href="https://matrix.to/#/@ana:x">@Ana Lima</a>"#;
        assert_eq!(read("oi @Ana Lima", html), "oi @Ana Lima");
    }

    #[test]
    fn hostile_html_does_not_crash() {
        // O que cabe em um evento, na menor pilha que o núcleo tem (Web).
        let test = || {
            for tag in ["<b>", "<code><b>", "<pre><b>", "<a href=\"https://matrix.to/#/@ana:x\"><b>"] {
                for depth in [1_900, 20_000] {
                    read("x", &format!("{tag}{}fim", "<b>".repeat(depth)));
                }
            }
            read("x", "<ol start=\"4294967295\"><li>a</li><li>b</li></ol>");
        };
        let thread = std::thread::Builder::new().stack_size(1 << 20).spawn(test);
        thread.expect("thread").join().expect("sem pânico");
    }

    #[test]
    fn rich_html_becomes_markdown() {
        let html = "<mx-reply><blockquote>antes</blockquote></mx-reply>\
            <p>Veja 🎉:</p><ul><li>um</li><li><strong>dois</strong></li></ul>\
            <pre><code class=\"language-rs\">let a = 1;\n</code></pre><blockquote><p>citado</p></blockquote>\
            <p><a href=\"https://matrix.to/#/@ana:x\">@ana:x</a> *literal*</p>";
        assert_eq!(
            read("Veja", html),
            "Veja 🎉:\n\n- um\n- **dois**\n\n```rs\nlet a = 1;\n```\n\n> citado\n\n@Ana \\*literal\\*"
        );
    }
}
