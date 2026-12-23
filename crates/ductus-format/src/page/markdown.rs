//! The Markdown of text boxes, for the screen and for the page's file.

use super::numbers::n3;
use ductus_core::TextBox;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

/// The inline HTML text boxes use (`<u>`, spans with color and size) as XHTML; sizes in em.
fn text_tag(tag: &str) -> Option<String> {
    if matches!(tag, "<u>" | "</u>" | "</span>") {
        return Some(tag.to_owned());
    }
    let style = tag.strip_prefix("<span style=\"")?.strip_suffix("\">")?;
    let mut out = Vec::new();
    for part in style.split(';') {
        let (name, value) = part.split_once(':')?;
        match name.trim() {
            "color" => {
                let hex = value.trim().strip_prefix('#')?;
                if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                out.push(format!("color:#{hex}"));
            }
            "font-size" => {
                let px: f64 = value.trim().strip_suffix("px")?.parse().ok()?;
                out.push(format!("font-size:{}em", n3(px / TextBox::FONT_SIZE)));
            }
            _ => return None,
        }
    }
    Some(format!(r#"<span style="{}">"#, out.join(";")))
}

/// Markdown as Qt may show it: of its HTML only the tags above, and no pictures. Qt would fetch
/// those itself, from this computer or the web, for a page that somebody else wrote.
pub fn safe_markdown(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut open = 0usize;
    // A tag alone on its line starts a block of raw HTML, up to the next empty line.
    let mut block = false;
    let mut line = 0;
    let mut i = 0;
    while let Some(c) = markdown[i..].chars().next() {
        let rest = &markdown[i..];
        let after = &rest[c.len_utf8()..];
        // Between tags Qt takes backslashes off first and reads HTML after that.
        let raw = open > 0 || block;
        let mut used = c.len_utf8();
        match c {
            '\\' => {
                let next = after.chars().next();
                used += next.map_or(0, char::len_utf8);
                match next {
                    Some('<') if raw => out.push_str("&lt;"),
                    Some('>') if raw => out.push_str("&gt;"),
                    Some('&') if raw => out.push_str("&amp;"),
                    _ => out.push_str(&rest[..used]),
                }
            }
            '<' => {
                let end = rest.find('>').map_or(0, |e| e + 1);
                let closes = rest.starts_with("</");
                if text_tag(&rest[..end]).is_some() && (open > 0 || !closes) {
                    open = if closes { open - 1 } else { open + 1 };
                    used = end;
                    out.push_str(&rest[..end]);
                    let alone = rest[end..].lines().next().unwrap_or("").trim().is_empty();
                    block |= alone && !markdown[line..i].contains(char::is_alphabetic);
                } else if raw {
                    out.push_str("&lt;");
                } else if after.starts_with(|n: char| n.is_ascii_alphabetic() || "/!?".contains(n))
                {
                    out.push_str("\\<");
                } else {
                    out.push('<');
                }
            }
            '!' if after.starts_with('[') => out.push_str("\\!"),
            _ => {
                if c == '\n' {
                    line = i + 1;
                    block &= !after.lines().next().unwrap_or("").trim().is_empty();
                }
                out.push(c);
            }
        }
        i += used;
    }
    out
}

/// Other raw HTML stays text, keeping the XML well formed; open tags close with their paragraph.
/// Browsers open these files too: links lead only to other pages, the web or mail, and there are
/// no pictures from elsewhere.
pub(super) fn markdown_html(markdown: &str) -> String {
    let mut open: Vec<&'static str> = Vec::new();
    let mut kept_links: Vec<bool> = Vec::new();
    let mut events = Vec::new();
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(Tag::Link { ref dest_url, .. }) => {
                // How deep the page lies isn't known here; deep enough for any link of ours.
                let safe = crate::links::resolve(&"x/".repeat(64), dest_url).is_some();
                kept_links.push(safe);
                if !safe {
                    continue;
                }
            }
            Event::End(TagEnd::Link) if !kept_links.pop().unwrap_or(false) => continue,
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => continue,
            Event::InlineHtml(ref html) => {
                let name = if html.contains("span") { "span" } else { "u" };
                events.push(match text_tag(html) {
                    Some(tag) if !tag.starts_with("</") => {
                        open.push(name);
                        Event::InlineHtml(tag.into())
                    }
                    Some(tag) if open.last() == Some(&name) => {
                        open.pop();
                        Event::InlineHtml(tag.into())
                    }
                    _ => Event::Text(html.clone()),
                });
                continue;
            }
            Event::Html(html) => {
                events.push(Event::Text(html));
                continue;
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell,
            ) => {
                let closing = open.drain(..).rev();
                events.extend(closing.map(|name| Event::InlineHtml(format!("</{name}>").into())));
            }
            _ => {}
        }
        events.push(event);
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    out
}
