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
        // look a few chars ahead for ';' (by char, so emoji / zero-width chars can't split)
        let window = rest.char_indices().nth(12).map_or(rest.len(), |(i, _)| i);
        let end = rest[..window].find(';');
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

/// Start of a heading line: HEAD then '1'..'3', then the heading text.
pub const HEAD: char = '\u{E010}';
pub const BOLD_OPEN: char = '\u{E003}';
pub const BOLD_CLOSE: char = '\u{E004}';
/// First char of bodies converted with formatting kept (older ones get refetched once).
pub const FORMATTED: char = '\u{E00F}';

fn css(style: &str, prop: &str) -> Option<String> {
    style.split(';').find_map(|d| {
        let (k, v) = d.split_once(':')?;
        (k.trim().eq_ignore_ascii_case(prop)).then(|| v.trim().to_ascii_lowercase())
    })
}

fn font_px(v: &str) -> Option<f32> {
    let num: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let n: f32 = num.parse().ok()?;
    if v.contains("pt") { Some(n * 1.333) } else if v.contains("em") { Some(n * 16.) } else { Some(n) }
}

struct Open {
    name: String,
    level: u8,
    bold: bool,
}

const VOID: &[&str] = &["br", "img", "hr", "meta", "link", "input", "col", "area", "base", "wbr", "source"];

/// Convert an HTML body to text that keeps its shape: links, headings (by tag or big font) and bold.
pub fn to_text(html: &str) -> String {
    let mut out = String::new();
    out.push(FORMATTED);
    let mut i = 0;
    let b = html;
    let mut skip_until: Option<&'static str> = None;
    let mut link: Option<(String, usize)> = None;
    let mut stack: Vec<Open> = vec![];
    let mut bold_on = false;
    let mut line_head = false; // current line already marked as heading
    let newline = |out: &mut String, bold_on: &mut bool, line_head: &mut bool| {
        if *bold_on {
            out.push(BOLD_CLOSE);
            *bold_on = false;
        }
        if !out.ends_with('\n') && !out.ends_with(FORMATTED) {
            out.push('\n');
        }
        *line_head = false;
    };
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
            let block = matches!(name.as_str(), "p" | "div" | "tr" | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "ul" | "ol" | "blockquote" | "section" | "center" | "header" | "footer");
            match name.as_str() {
                "style" | "script" | "head" | "title" if !closing => {
                    skip_until = Some(match name.as_str() { "style" => "style", "script" => "script", "head" => "head", _ => "title" });
                    continue;
                }
                "br" => newline(&mut out, &mut bold_on, &mut line_head),
                "li" if !closing => {
                    newline(&mut out, &mut bold_on, &mut line_head);
                    out.push_str("• ");
                }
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
                        let text: String = out[start..].chars().filter(|c| *c != BOLD_OPEN && *c != BOLD_CLOSE).collect::<String>().trim().to_string();
                        out.truncate(start);
                        if !text.is_empty() {
                            out.push(LINK_OPEN);
                            out.push_str(&text);
                            out.push(LINK_MID);
                            out.push_str(&href);
                            out.push(LINK_CLOSE);
                        }
                    }
                }
                _ => {}
            }
            if block {
                newline(&mut out, &mut bold_on, &mut line_head);
                // paragraphs and lists get a blank line around them
                if matches!(name.as_str(), "p" | "ul" | "ol" | "blockquote") && !out.ends_with("\n\n") && !out.ends_with(FORMATTED) {
                    out.push('\n');
                }
            }
            // style stack (headings, big fonts, bold)
            if VOID.contains(&name.as_str()) || inner.ends_with('/') {
                continue;
            }
            if closing {
                if let Some(pos) = stack.iter().rposition(|o| o.name == name) {
                    stack.truncate(pos);
                }
            } else if !name.is_empty() {
                let style = attr(tag, "style").unwrap_or_default();
                let size = css(&style, "font-size").and_then(|v| font_px(&v));
                let level = match name.as_str() {
                    "h1" => 1,
                    "h2" => 2,
                    "h3" | "h4" => 3,
                    _ => match size {
                        Some(px) if px >= 26. => 1,
                        Some(px) if px >= 21. => 2,
                        Some(px) if px >= 18. => 3,
                        _ => 0,
                    },
                };
                let weight = css(&style, "font-weight").unwrap_or_default();
                let bold = matches!(name.as_str(), "b" | "strong" | "th") || weight == "bold" || weight == "bolder" || weight.parse::<u32>().is_ok_and(|w| w >= 600);
                stack.push(Open { name, level, bold });
                if stack.len() > 200 {
                    stack.drain(..100);
                }
            }
            continue;
        }
        let next = rest.find('<').unwrap_or(rest.len());
        if skip_until.is_none() {
            let chunk = decode_entities(&rest[..next]);
            let level = stack.iter().filter(|o| o.level > 0).map(|o| o.level).min().unwrap_or(0);
            let bold = stack.iter().any(|o| o.bold);
            for c in chunk.chars() {
                if c.is_whitespace() {
                    if !out.ends_with([' ', '\n', FORMATTED]) {
                        out.push(' ');
                    }
                    continue;
                }
                // a heading starts its own line
                if level > 0 && !line_head {
                    let line_start = out.rfind('\n').map(|p| p + 1).unwrap_or(FORMATTED.len_utf8());
                    if !out[line_start..].trim().is_empty() {
                        newline(&mut out, &mut bold_on, &mut line_head);
                    } else {
                        out.truncate(line_start);
                    }
                    out.push(HEAD);
                    out.push(char::from(b'0' + level));
                    line_head = true;
                } else if level == 0 && line_head {
                    newline(&mut out, &mut bold_on, &mut line_head);
                }
                if level == 0 && bold != bold_on {
                    out.push(if bold { BOLD_OPEN } else { BOLD_CLOSE });
                    bold_on = bold;
                }
                out.push(c);
            }
        }
        i += next;
    }
    if bold_on {
        out.push(BOLD_CLOSE);
    }
    let mut tidy = String::new();
    let mut blank = 0;
    for line in out.lines() {
        let l = line.trim();
        let empty = l.chars().all(|c| c.is_whitespace() || c == BOLD_OPEN || c == BOLD_CLOSE || c == FORMATTED);
        if empty && !l.contains(FORMATTED) {
            blank += 1;
            if blank > 1 {
                continue;
            }
            tidy.push('\n');
            continue;
        }
        blank = 0;
        tidy.push_str(l);
        tidy.push('\n');
    }
    tidy.trim_end().to_string()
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
    if !body.chars().any(|c| ('\u{E000}'..='\u{E01F}').contains(&c)) {
        return body.to_string();
    }
    let mut out = String::new();
    let mut in_url = false;
    let mut after_head = false;
    for c in body.chars() {
        if after_head {
            after_head = false;
            continue; // the level digit
        }
        match c {
            HEAD => after_head = true,
            BOLD_OPEN | BOLD_CLOSE | FORMATTED => {}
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
        assert_eq!(plain(&readable("<!DOCTYPE html><html><head><title>x</title></head><body><p>Hi</p></body></html>")), "Hi");
        assert!(!looks_like_html("Hello <b>there</b>"));
    }

    #[test]
    fn keeps_shape() {
        let h = r#"<h1>Your invoice</h1><p>Hello <b>Sultan</b>, total due</p><td style="font-size:24px;font-weight:700">AED 2,630</td><p>Thanks</p>"#;
        let t = to_text(h);
        let lines: Vec<&str> = t.trim_start_matches(FORMATTED).lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(lines[0], format!("{HEAD}1Your invoice"));
        assert_eq!(lines[1], format!("Hello {BOLD_OPEN}Sultan{BOLD_CLOSE}, total due"));
        assert_eq!(lines[2], format!("{HEAD}2AED 2,630"));
        assert_eq!(plain(&t).trim(), "Your invoice\n\nHello Sultan, total due\n\nAED 2,630\n\nThanks");
    }

    #[test]
    fn entity_near_multibyte_chars() {
        // a stray '&' followed by zero-width joiners used to crash the app
        let s = "&nbsp;\u{200c}&\u{200c}\u{200c}\u{200c}\u{200c}\u{200c} x";
        let _ = decode_entities(s);
        assert_eq!(decode_entities("&amp;\u{200c}"), "&\u{200c}");
        assert_eq!(decode_entities("&😀😀😀😀;"), "&😀😀😀😀;");
    }

    #[test]
    fn entities() {
        assert_eq!(decode_entities("Here&#39;s &amp; &lt;b&gt; &#x41; &bogus"), "Here's & <b> A &bogus");
    }

    #[test]
    fn links_survive() {
        let h = r#"<html><head><style>p{color:red}</style></head><body><p>To learn how, <a href="https://snap.com/help?x=1&amp;y=2">go here</a>.</p><p>Thanks,<br>Team</p></body></html>"#;
        let t = to_text(h);
        assert_eq!(plain(&t), "To learn how, go here.\n\nThanks,\nTeam");
        assert!(t.contains(&format!("{LINK_OPEN}go here{LINK_MID}https://snap.com/help?x=1&y=2{LINK_CLOSE}")));
    }
}
