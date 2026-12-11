//! Pulling the extras out of a raw email: attachments, calendar invites, unsubscribe links.

use mail_parser::{Message as Parsed, MimeHeaders};

use crate::model::{Attachment, Extra, Invite};

/// Don't keep anything bigger than this on disk.
const MAX_ATTACHMENT_BYTES: usize = 15 * 1024 * 1024;

fn safe_name(n: &str) -> String {
    let cleaned: String = n.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    let t = cleaned.trim().trim_matches('.');
    if t.is_empty() { "file".into() } else { t.chars().take(100).collect() }
}

pub fn from_parsed(p: &Parsed, key: &str) -> Extra {
    let mut ex = Extra::default();
    ex.unsub = p.header_raw("List-Unsubscribe").unwrap_or("").trim().to_string();
    ex.unsub_post = p.header_raw("List-Unsubscribe-Post").map(|v| v.to_lowercase().contains("one-click")).unwrap_or(false);

    let dir = crate::paths::data_dir().join("att").join(safe_name(&key.replace(['/', ':'], "_")));
    for part in p.attachments() {
        let mime = part
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")).to_lowercase())
            .unwrap_or_else(|| "application/octet-stream".into());
        let data = part.contents();
        if mime == "text/calendar" || mime == "application/ics" {
            if ex.invite.is_none() {
                if let Ok(t) = std::str::from_utf8(data) {
                    ex.invite = parse_ics(t);
                }
            }
            continue;
        }
        let name = part.attachment_name().map(|s| s.to_string()).unwrap_or_else(|| format!("attachment.{}", mime.rsplit('/').next().unwrap_or("bin")));
        let mut att = Attachment { name: name.clone(), mime, size: data.len() as u64, path: String::new() };
        if !data.is_empty() && data.len() <= MAX_ATTACHMENT_BYTES && std::fs::create_dir_all(&dir).is_ok() {
            let path = dir.join(safe_name(&name));
            if std::fs::write(&path, data).is_ok() {
                att.path = path.to_string_lossy().into_owned();
            }
        }
        ex.attachments.push(att);
    }
    ex
}

fn unfold(s: &str) -> String {
    s.replace("\r\n ", "").replace("\r\n\t", "").replace("\n ", "").replace("\n\t", "")
}

/// "20261215T090000Z" / "20261215T090000" / "20261215" -> unix seconds (floating times are read as UTC).
fn ics_time(v: &str) -> Option<i64> {
    let v = v.trim();
    let (d, t) = match v.split_once('T') {
        Some((d, t)) => (d, t.trim_end_matches('Z')),
        None => (v, "000000"),
    };
    let dt = chrono::NaiveDateTime::parse_from_str(&format!("{d}T{t}"), "%Y%m%dT%H%M%S").ok()?;
    Some(dt.and_utc().timestamp())
}

fn field(ics: &str, name: &str) -> Option<String> {
    for line in ics.lines() {
        let (head, val) = line.split_once(':')?.to_owned();
        let key = head.split(';').next().unwrap_or("");
        if key.eq_ignore_ascii_case(name) {
            return Some(val.replace("\\n", " ").replace("\\,", ",").trim().to_string());
        }
    }
    None
}

pub fn parse_ics(text: &str) -> Option<Invite> {
    let ics = unfold(text);
    // only the first VEVENT
    let start = ics.find("BEGIN:VEVENT")?;
    let ev = &ics[start..];
    let get = |n: &str| -> Option<String> {
        ev.lines().find_map(|l| {
            let (head, val) = l.split_once(':')?;
            (head.split(';').next()?.eq_ignore_ascii_case(n)).then(|| val.replace("\\n", " ").replace("\\,", ",").trim().to_string())
        })
    };
    let _ = field; // helper kept for future fields
    let s = ics_time(&get("DTSTART")?)?;
    let e = get("DTEND").and_then(|v| ics_time(&v)).unwrap_or(s + 3600);
    Some(Invite {
        title: get("SUMMARY").unwrap_or_else(|| "Invitation".into()),
        start: s,
        end: e,
        location: get("LOCATION").unwrap_or_default(),
        organizer: get("ORGANIZER").map(|o| o.trim_start_matches("mailto:").trim_start_matches("MAILTO:").to_string()).unwrap_or_default(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsubPlan {
    /// POST to this URL (RFC 8058): one click, no browser
    OneClick(String),
    /// open this page in the browser
    OpenUrl(String),
    Mailto { addr: String, subject: String },
    None,
}

pub fn unsub_plan(ex: &Extra) -> UnsubPlan {
    let items: Vec<&str> = ex.unsub.split(',').map(|x| x.trim().trim_start_matches('<').trim_end_matches('>')).filter(|x| !x.is_empty()).collect();
    if let Some(u) = items.iter().find(|x| x.starts_with("https://")) {
        return if ex.unsub_post { UnsubPlan::OneClick(u.to_string()) } else { UnsubPlan::OpenUrl(u.to_string()) };
    }
    if let Some(u) = items.iter().find(|x| x.starts_with("http://")) {
        return UnsubPlan::OpenUrl(u.to_string());
    }
    if let Some(m) = items.iter().find(|x| x.to_lowercase().starts_with("mailto:")) {
        let rest = &m[7..];
        let (addr, q) = rest.split_once('?').unwrap_or((rest, ""));
        let subject = q.split('&').find_map(|kv| kv.strip_prefix("subject=")).unwrap_or("unsubscribe").replace('+', " ").replace("%20", " ");
        return UnsubPlan::Mailto { addr: addr.to_string(), subject };
    }
    UnsubPlan::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ics() {
        let t = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20261215T090000Z\r\nDTEND:20261215T093000Z\r\nSUMMARY:Launch Strategy Chat\r\nLOCATION:Meet\r\nORGANIZER;CN=Allie:mailto:allie@acme.co\r\nEND:VEVENT\r\nEND:VCALENDAR";
        let i = parse_ics(t).unwrap();
        assert_eq!(i.title, "Launch Strategy Chat");
        assert_eq!(i.end - i.start, 1800);
        assert_eq!(i.organizer, "allie@acme.co");
        assert!(parse_ics("nothing").is_none());
    }

    #[test]
    fn unsubscribe() {
        let mut ex = Extra { unsub: "<mailto:u@x.com?subject=unsub>, <https://x.com/u?t=1>".into(), ..Default::default() };
        assert_eq!(unsub_plan(&ex), UnsubPlan::OpenUrl("https://x.com/u?t=1".into()));
        ex.unsub_post = true;
        assert_eq!(unsub_plan(&ex), UnsubPlan::OneClick("https://x.com/u?t=1".into()));
        ex.unsub = "<mailto:u@x.com?subject=please%20remove>".into();
        assert_eq!(unsub_plan(&ex), UnsubPlan::Mailto { addr: "u@x.com".into(), subject: "please remove".into() });
        ex.unsub = String::new();
        assert_eq!(unsub_plan(&ex), UnsubPlan::None);
    }
}
