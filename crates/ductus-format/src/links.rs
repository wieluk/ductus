//! Links from text boxes to other pages: relative paths, so they also work in a browser.

use crate::browse::moved;
use crate::library::{PAGE_EXTENSION, PDF_EXTENSION, pdf_stem, split};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A page or PDF of the library, which may no longer be there; `sheet` is from 0.
    Page { path: String, sheet: Option<usize> },
    /// A web or mail address.
    Web(String),
}

fn parent(path: &str) -> &str {
    split(path).0
}

fn name(path: &str) -> &str {
    let file = split(path).1;
    pdf_stem(file).unwrap_or(file)
}

fn decoded(part: &str) -> Option<String> {
    let mut out = Vec::with_capacity(part.len());
    let mut bytes = part.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// Letters of any language stay readable; everything Markdown or a URL gives a meaning is encoded.
fn encode(part: &str, out: &mut String) {
    use std::fmt::Write;
    for c in part.chars() {
        if c.is_alphanumeric() || "-_.".contains(c) {
            out.push(c);
        } else {
            let mut buffer = [0; 4];
            for b in c.encode_utf8(&mut buffer).bytes() {
                write!(out, "%{b:02X}").unwrap();
            }
        }
    }
}

/// Where a link on `page` leads; None for what is never followed, such as anything outside the
/// library.
pub fn resolve(page: &str, url: &str) -> Option<Link> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return Some(Link::Web(url.to_owned()));
    }
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let mut parts: Vec<String> = parent(page)
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => {
                let part = decoded(part)?;
                // "file:" and "C:" are no names of ours, and a decoded ".." is no way up.
                if matches!(part.as_str(), "" | "." | "..") || part.contains(['/', '\\', ':']) {
                    return None;
                }
                parts.push(part);
            }
        }
    }
    let path = parts.join("/");
    let (stem, extension) = path.rsplit_once('.')?;
    if extension.eq_ignore_ascii_case(PDF_EXTENSION) {
        let sheet = fragment
            .strip_prefix("page=")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1));
        return Some(Link::Page { path, sheet });
    }
    (extension.eq_ignore_ascii_case(PAGE_EXTENSION)).then(|| Link::Page {
        path: stem.to_owned(),
        sheet: None,
    })
}

/// The address of `target` as a link on `page` has it.
pub fn url(page: &str, target: &str, sheet: Option<usize>) -> String {
    let from: Vec<&str> = parent(page).split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = target.split('/').collect();
    let shared = from
        .iter()
        .zip(&to[..to.len() - 1])
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = "../".repeat(from.len() - shared);
    for (i, part) in to[shared..].iter().enumerate() {
        if i > 0 {
            out.push('/');
        }
        encode(part, &mut out);
    }
    if pdf_stem(to[to.len() - 1]).is_none() {
        out.push('.');
        out.push_str(PAGE_EXTENSION);
    } else if let Some(sheet) = sheet {
        out.push_str(&format!("#page={}", sheet + 1));
    }
    out
}

/// Every link in a text box, with where it is written.
fn links(markdown: &str) -> Vec<(Range<usize>, String)> {
    if !markdown.contains("](") {
        return Vec::new();
    }
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut open = Vec::new();
    let mut out = Vec::new();
    for (event, range) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => open.push(dest_url.into_string()),
            Event::End(TagEnd::Link) => out.extend(open.pop().map(|url| (range, url))),
            _ => {}
        }
    }
    out
}

/// The addresses of all links in a text box.
pub fn urls(markdown: &str) -> Vec<String> {
    links(markdown).into_iter().map(|(_, url)| url).collect()
}

/// The pages the text on `page` links to.
pub fn targets(page: &str, markdown: &str) -> Vec<String> {
    let pages = urls(markdown)
        .into_iter()
        .filter_map(|url| match resolve(page, &url)? {
            Link::Page { path, .. } => Some(path),
            Link::Web(_) => None,
        });
    pages.collect()
}

/// The same text once `from` has become `to`, which may also have moved the page it is on (from
/// `page_before` to `page`). None if no link changes.
pub fn follow_move(
    markdown: &str,
    page_before: &str,
    page: &str,
    from: &str,
    to: &str,
) -> Option<String> {
    let mut out = String::with_capacity(markdown.len() + 32);
    let mut copied = 0;
    for (range, old) in links(markdown) {
        let Some(Link::Page { path, sheet }) = resolve(page_before, &old) else {
            continue;
        };
        let target = moved(&path, from, to).unwrap_or_else(|| path.clone());
        if target == path && parent(page) == parent(page_before) {
            continue;
        }
        let written = &markdown[range.clone()];
        let Some(end) = written.rfind("](") else {
            continue;
        };
        let label = written[1..end].replace('\\', "");
        out.push_str(&markdown[copied..range.start]);
        // Named after the page, it goes on being so.
        if label == name(&path) && name(&target) != label {
            out.push('[');
            out.push_str(&escape_markdown(name(&target)));
        } else {
            out.push_str(&written[..end]);
        }
        out.push_str("](");
        out.push_str(&url(page, &target, sheet));
        out.push(')');
        copied = range.end;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&markdown[copied..]);
    (out != markdown).then_some(out)
}

/// Text that Markdown shows unchanged.
pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if "\\`*_~<>[]|&#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(path: &str, sheet: Option<usize>) -> Option<Link> {
        Some(Link::Page {
            path: path.into(),
            sheet,
        })
    }

    #[test]
    fn addresses_lead_back_to_their_page() {
        for (from, to, sheet, address) in [
            ("Math/Limits", "Math/Series", None, "Series.svg"),
            (
                "Math/Limits",
                "Exam (1) & more",
                None,
                "../Exam%20%281%29%20%26%20more.svg",
            ),
            ("Top", "Math/A/Übung 1", None, "Math/A/Übung%201.svg"),
            (
                "Math/A/x",
                "Math/B/script.pdf",
                Some(2),
                "../B/script.pdf#page=3",
            ),
            ("Math/v1.2", "Math/v1.3", None, "v1.3.svg"),
        ] {
            assert_eq!(url(from, to, sheet), address);
            assert_eq!(resolve(from, address), page(to, sheet), "{address}");
        }
    }

    #[test]
    fn nothing_outside_the_library_is_followed() {
        for address in [
            "../../x.svg",
            "/etc/x.svg",
            "file:///x.svg",
            "%2e%2e/%2e%2e/x.svg",
            "a%2f..%2fx.svg",
            "C:/x.svg",
            "javascript:x.svg",
            "notes.txt",
            "",
        ] {
            assert_eq!(resolve("Math/Limits", address), None, "{address}");
        }
        assert_eq!(
            resolve("a", "https://example.org/x"),
            Some(Link::Web("https://example.org/x".into()))
        );
    }

    #[test]
    fn links_follow_renames_and_moves() {
        let text =
            "See [Series](Series.svg), [there](Series.svg) and [web](https://a.b/Series.svg).";
        assert_eq!(targets("Math/Limits", text), ["Math/Series", "Math/Series"]);
        // The target is renamed, and the link that had its name with it.
        assert_eq!(
            follow_move(
                text,
                "Math/Limits",
                "Math/Limits",
                "Math/Series",
                "Math/Sums [2]"
            )
            .unwrap(),
            "See [Sums \\[2\\]](Sums%20%5B2%5D.svg), [there](Sums%20%5B2%5D.svg) and [web](https://a.b/Series.svg)."
        );
        // The page itself moves.
        assert_eq!(
            follow_move(text, "Math/Limits", "Limits", "Math/Limits", "Limits").unwrap(),
            "See [Series](Math/Series.svg), [there](Math/Series.svg) and [web](https://a.b/Series.svg)."
        );
        // Both move with their folder: nothing to change.
        assert_eq!(
            follow_move(text, "Math/Limits", "Old/Math/Limits", "Math", "Old/Math"),
            None
        );
        assert_eq!(follow_move("no link", "a", "b", "a", "b"), None);
    }
}
