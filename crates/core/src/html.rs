//! HTML email -> readable text that keeps its links.
//! A link becomes LINK_OPEN text LINK_MID url LINK_CLOSE so the reader can show "go here" as a
//! clickable word instead of losing the URL (what mail-parser's own conversion does).

pub const LINK_OPEN: char = '\u{E000}';
pub const LINK_MID: char = '\u{E001}';
pub const LINK_CLOSE: char = '\u{E002}';

pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[..rest.len().min(12)].find(';');
        let decoded = end.and_then(|e| {
            let ent = &rest[1..e];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "zwnj" | "zwj" | "shy" => Some('\u{200B}'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "trade" => Some('™'),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "hellip" => Some('…'),
                "rsquo" | "lsquo" => Some('\''),
                "rdquo" | "ldquo" => Some('"'),
                "bull" | "middot" => Some('·'),
                _ => {
                    let n = ent.strip_prefix('#')?;
                    let v = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok()? } else { n.parse().ok()? };
                    char::from_u32(v)
                }
            }?;
            Some((c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                if c != '\u{200B}' {
                    out.push(c);
                }
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find(name) {
        let at = from + i;
        let before_ok = at == 0 || !low.as_bytes()[at - 1].is_ascii_alphanumeric();
        let after = low[at + name.len()..].trim_start();
        if before_ok && after.starts_with('=') {
            let v = tag[tag.len() - after.len() + 1..].trim_start();
            let (q, body) = match v.chars().next()? {
                '"' => ('"', &v[1..]),
                '\'' => ('\'', &v[1..]),
                _ => (' ', v),
            };
            let end = body.find(|c: char| c == q || (q == ' ' && (c == '>' || c.is_whitespace()))).unwrap_or(body.len());
            return Some(decode_entities(&body[..end]));
        }
        from = at + name.len();
    }
    None
}

/// Convert an HTML body to text with link markers.
pub fn to_text(html: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    let b = html;
    let mut skip_until: Option<&'static str> = None;
    let mut link: Option<(String, usize)> = None; // (href, start of link text in out)
    while i < b.len() {
        let rest = &b[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with('<') {
            let end = rest.find('>').map(|e| e + 1).unwrap_or(rest.len());
            let tag = &rest[..end];
            i += end;
            let inner = tag.trim_start_matches('<').trim_end_matches('>').trim();
            let closing = inner.starts_with('/');
            let name: String = inner.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            if let Some(stop) = skip_until {
                if closing && name == stop {
                    skip_until = None;
                }
                continue;
            }
            match name.as_str() {
                "style" | "script" | "head" | "title" if !closing => skip_until = Some(match name.as_str() { "style" => "style", "script" => "script", "head" => "head", _ => "title" }),
                "br" => out.push('\n'),
                "p" | "div" | "tr" | "table" | "h1" | "h2" | "h3" | "h4" | "ul" | "ol" | "blockquote" | "section" | "center" => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                "li" if !closing => out.push_str("\n• "),
                "td" | "th" if closing => out.push(' '),
                "img" => {
                    if let Some(alt) = attr(tag, "alt").filter(|a| !a.trim().is_empty() && a.len() < 40) {
                        out.push_str(alt.trim());
                    }
                }
                "a" if !closing => {
                    if let Some(h) = attr(tag, "href").filter(|h| h.starts_with("http")) {
                        link = Some((h, out.len()));
                    }
                }
                "a" if closing => {
                    if let Some((href, start)) = link.take() {
                        let text = out[start..].trim().to_string();
                        out.truncate(start);
                        if text.is_empty() {
                            continue;
                        }
                        out.push(LINK_OPEN);
                        out.push_str(&text);
                        out.push(LINK_MID);
                        out.push_str(&href);
                        out.push(LINK_CLOSE);
                    }
                }
                _ => {}
            }
            continue;
        }
        let next = rest.find('<').unwrap_or(rest.len());
        if skip_until.is_none() {
            let chunk = decode_entities(&rest[..next]);
            // collapse whitespace like a browser
            for c in chunk.chars() {
                if c.is_whitespace() {
                    if !out.ends_with([' ', '\n']) && !out.is_empty() {
                        out.push(' ');
                    }
                } else {
                    out.push(c);
                }
            }
        }
        i += next;
    }
    // tidy: trim each line, max one blank line in a row
    let mut tidy = String::new();
    let mut blank = 0;
    for line in out.lines() {
        let l = line.trim();
        if l.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        tidy.push_str(l);
        tidy.push('\n');
    }
    tidy.trim().to_string()
}

/// Some senders put raw HTML in the text/plain part. Spot that and convert it.
pub fn looks_like_html(s: &str) -> bool {
    let head: String = s.trim_start().chars().take(300).collect::<String>().to_ascii_lowercase();
    head.starts_with("<!doctype") || head.starts_with("<html") || head.contains("<body") || (head.starts_with('<') && head.contains("</") && head.contains("<table"))
}

/// Body ready to show: HTML (even when it came as "text") becomes text with links.
pub fn readable(body: &str) -> String {
    if looks_like_html(body) { to_text(body) } else { body.to_string() }
}

/// Body with link markers turned back into plain text (for quoting, search, AI).
pub fn plain(body: &str) -> String {
    if !body.contains(LINK_OPEN) {
        return body.to_string();
    }
    let mut out = String::new();
    let mut in_url = false;
    for c in body.chars() {
        match c {
            LINK_OPEN => {}
            LINK_MID => in_url = true,
            LINK_CLOSE => in_url = false,
            _ if in_url => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_in_text_part() {
        assert!(looks_like_html("<!DOCTYPE html>\n<html><body>Hi</body></html>"));
        assert_eq!(readable("<!DOCTYPE html><html><head><title>x</title></head><body><p>Hi</p></body></html>"), "Hi");
        assert!(!looks_like_html("Hello <b>there</b>"));
    }

    #[test]
    fn entities() {
        assert_eq!(decode_entities("Here&#39;s &amp; &lt;b&gt; &#x41; &bogus"), "Here's & <b> A &bogus");
    }

    #[test]
    fn links_survive() {
        let h = r#"<html><head><style>p{color:red}</style></head><body><p>To learn how, <a href="https://snap.com/help?x=1&amp;y=2">go here</a>.</p><p>Thanks,<br>Team</p></body></html>"#;
        let t = to_text(h);
        assert_eq!(t, format!("To learn how, {LINK_OPEN}go here{LINK_MID}https://snap.com/help?x=1&y=2{LINK_CLOSE}.\nThanks,\nTeam"));
        assert_eq!(plain(&t), "To learn how, go here.\nThanks,\nTeam");
    }
}
