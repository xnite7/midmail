//! Gmail REST. Incremental sync via history.list (cheap: 2 quota units per poll).

use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures::stream::{self, StreamExt};
use mail_builder::MessageBuilder;
use mail_parser::{Address, MessageParser};
use reqwest::{Client, StatusCode};
use serde::Deserialize;

use crate::model::{Draft, Message};
use crate::provider::SyncResult;

const BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const FULL_SYNC_COUNT: usize = 40;
/// Skip downloading raw bodies of huge messages (attachments); use metadata+snippet instead.
const MAX_RAW_BYTES: u64 = 3_000_000;

#[derive(Deserialize)]
struct ListResp {
    #[serde(default)]
    messages: Vec<IdRef>,
}
#[derive(Deserialize)]
struct IdRef {
    id: String,
}
#[derive(Deserialize)]
struct Profile {
    #[serde(rename = "historyId")]
    history_id: String,
}
#[derive(Deserialize)]
struct HistoryResp {
    #[serde(default)]
    history: Vec<History>,
    #[serde(rename = "historyId")]
    history_id: Option<String>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}
#[derive(Deserialize, Default)]
struct History {
    #[serde(default, rename = "messagesAdded")]
    added: Vec<MsgWrap>,
    #[serde(default, rename = "labelsAdded")]
    labels_added: Vec<MsgWrap>,
    #[serde(default, rename = "labelsRemoved")]
    labels_removed: Vec<MsgWrap>,
    #[serde(default, rename = "messagesDeleted")]
    deleted: Vec<MsgWrap>,
}
#[derive(Deserialize)]
struct MsgWrap {
    message: IdRef,
}
#[derive(Deserialize)]
pub(crate) struct RawMsg {
    id: String,
    #[serde(rename = "threadId", default)]
    thread_id: String,
    #[serde(rename = "labelIds", default)]
    labels: Vec<String>,
    #[serde(default)]
    snippet: String,
    #[serde(rename = "internalDate", default)]
    internal_date: String,
    #[serde(rename = "sizeEstimate", default)]
    size: u64,
    raw: Option<String>,
}

pub(crate) enum Fetched {
    Gone,
    NotInInbox,
    Msg(Message),
}

async fn get_json<T: for<'de> Deserialize<'de>>(http: &Client, tok: &str, url: &str) -> Result<T> {
    let r = http.get(url).bearer_auth(tok).send().await?;
    if !r.status().is_success() {
        let s = r.status();
        bail!("gmail {s}: {}", r.text().await.unwrap_or_default());
    }
    Ok(r.json().await?)
}

fn addr_parts(a: Option<&Address>) -> (String, String) {
    a.and_then(|a| a.first())
        .map(|x| (x.name().unwrap_or("").to_string(), x.address().unwrap_or("").to_string()))
        .unwrap_or_default()
}

pub(crate) fn parse_raw(account_id: &str, m: &RawMsg) -> Option<Message> {
    let bytes = URL_SAFE_NO_PAD.decode(m.raw.as_ref()?.trim_end_matches('=')).ok()?;
    let p = MessageParser::default().parse(&bytes)?;
    let (from_name, from_addr) = addr_parts(p.from());
    let to_addrs = p
        .to()
        .map(|a| a.iter().filter_map(|x| x.address()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    // Prefer our own HTML conversion: it keeps links ("go here" stays clickable).
    let body = match p.body_html(0) {
        Some(h) if !h.trim().is_empty() => crate::html::to_text(&h),
        _ => p.body_text(0).map(|b| crate::html::readable(b.trim())).unwrap_or_default(),
    };
    let date_ms: i64 = m.internal_date.parse().unwrap_or(0);
    let has_unsub = p.header("List-Unsubscribe").is_some();
    let bulk = crate::triage::is_bulk(&from_addr, &from_name, &body, has_unsub);
    Some(Message {
        id: Message::local_id(account_id, &m.id),
        account_id: account_id.to_string(),
        remote_id: m.id.clone(),
        thread_id: m.thread_id.clone(),
        message_id_hdr: p.message_id().map(|s| format!("<{s}>")).unwrap_or_default(),
        from_name,
        from_addr,
        to_addrs,
        subject: p.subject().unwrap_or("").to_string(),
        snippet: crate::html::decode_entities(&m.snippet),
        body,
        date: date_ms / 1000,
        unread: m.labels.iter().any(|l| l == "UNREAD"),
        bulk,
        snoozed_until: 0,
        extra: crate::extras::from_parsed(&p, &Message::local_id(account_id, &m.id)),
        ..Default::default()
    })
}

pub(crate) async fn fetch_one(http: &Client, tok: &str, account_id: &str, id: &str) -> Result<Fetched> {
    // First ask for metadata-ish (tiny) to know labels/size; only pull raw for inbox + reasonable size.
    let url = format!("{BASE}/messages/{id}?format=minimal");
    let r = http.get(&url).bearer_auth(tok).send().await?;
    if r.status() == StatusCode::NOT_FOUND {
        return Ok(Fetched::Gone);
    }
    if !r.status().is_success() {
        bail!("gmail {}: {}", r.status(), r.text().await.unwrap_or_default());
    }
    let mini: RawMsg = r.json().await?;
    if !mini.labels.iter().any(|l| l == "INBOX") {
        return Ok(Fetched::NotInInbox);
    }
    let full = if mini.size > MAX_RAW_BYTES {
        // metadata only
        let mut m = mini;
        m.raw = None;
        return Ok(Fetched::Msg(stub_from_metadata(http, tok, account_id, m).await?));
    } else {
        let url = format!("{BASE}/messages/{id}?format=raw");
        let r = http.get(&url).bearer_auth(tok).send().await?;
        if !r.status().is_success() {
            bail!("gmail {}: {}", r.status(), r.text().await.unwrap_or_default());
        }
        r.json::<RawMsg>().await?
    };
    parse_raw(account_id, &full).map(Fetched::Msg).ok_or_else(|| anyhow!("could not parse message {id}"))
}

async fn stub_from_metadata(http: &Client, tok: &str, account_id: &str, m: RawMsg) -> Result<Message> {
    let url = format!("{BASE}/messages/{}?format=metadata&metadataHeaders=From&metadataHeaders=Subject&metadataHeaders=List-Unsubscribe", m.id);
    let v: serde_json::Value = get_json(http, tok, &url).await?;
    let hdr = |n: &str| {
        v["payload"]["headers"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["name"].as_str().map(|x| x.eq_ignore_ascii_case(n)).unwrap_or(false)))
            .and_then(|h| h["value"].as_str())
            .unwrap_or("")
            .to_string()
    };
    let from = hdr("From");
    let (name, addr) = split_from(&from);
    let bulk = crate::triage::is_bulk(&addr, &name, &m.snippet, v["payload"]["headers"].to_string().contains("List-Unsubscribe"));
    Ok(Message {
        id: Message::local_id(account_id, &m.id),
        account_id: account_id.to_string(),
        remote_id: m.id.clone(),
        thread_id: m.thread_id,
        message_id_hdr: String::new(),
        from_name: name,
        from_addr: addr,
        to_addrs: String::new(),
        subject: hdr("Subject"),
        snippet: m.snippet.clone(),
        body: m.snippet,
        date: m.internal_date.parse::<i64>().unwrap_or(0) / 1000,
        unread: m.labels.iter().any(|l| l == "UNREAD"),
        bulk,
        snoozed_until: 0,
        ..Default::default()
    })
}

fn split_from(s: &str) -> (String, String) {
    if let (Some(l), Some(r)) = (s.rfind('<'), s.rfind('>')) {
        if l < r {
            return (s[..l].trim().trim_matches('"').to_string(), s[l + 1..r].trim().to_string());
        }
    }
    (String::new(), s.trim().to_string())
}

pub async fn sync(http: &Client, tok: &str, account_id: &str, state: Option<&str>) -> Result<SyncResult> {
    match state {
        None => full_sync(http, tok, account_id).await,
        Some(h) => match incremental(http, tok, account_id, h).await {
            Err(e) if e.to_string().contains("gmail 404") => full_sync(http, tok, account_id).await,
            other => other,
        },
    }
}

async fn full_sync(http: &Client, tok: &str, account_id: &str) -> Result<SyncResult> {
    let profile: Profile = get_json(http, tok, &format!("{BASE}/profile")).await?;
    let list: ListResp =
        get_json(http, tok, &format!("{BASE}/messages?labelIds=INBOX&maxResults={FULL_SYNC_COUNT}")).await?;
    let ids: Vec<String> = list.messages.into_iter().map(|m| m.id).collect();
    let (upserts, removed) = fetch_many(http, tok, account_id, ids).await?;
    Ok(SyncResult { upserts, removed, new_state: profile.history_id })
}

async fn incremental(http: &Client, tok: &str, account_id: &str, start: &str) -> Result<SyncResult> {
    let mut touched: Vec<String> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();
    let mut latest = start.to_string();
    let mut page: Option<String> = None;
    loop {
        let mut url = format!(
            "{BASE}/history?startHistoryId={start}&labelId=INBOX&historyTypes=messageAdded&historyTypes=labelAdded&historyTypes=labelRemoved&historyTypes=messageDeleted"
        );
        if let Some(p) = &page {
            url.push_str(&format!("&pageToken={p}"));
        }
        let r: HistoryResp = get_json(http, tok, &url).await?;
        for h in r.history {
            for m in h.added.into_iter().chain(h.labels_added).chain(h.labels_removed) {
                if !touched.contains(&m.message.id) {
                    touched.push(m.message.id);
                }
            }
            for m in h.deleted {
                deleted.push(m.message.id);
            }
        }
        if let Some(h) = r.history_id {
            latest = h;
        }
        match r.next_page_token {
            Some(t) => page = Some(t),
            None => break,
        }
    }
    let (upserts, mut removed) = fetch_many(http, tok, account_id, touched).await?;
    removed.extend(deleted);
    Ok(SyncResult { upserts, removed, new_state: latest })
}

async fn fetch_many(http: &Client, tok: &str, account_id: &str, ids: Vec<String>) -> Result<(Vec<Message>, Vec<String>)> {
    let results: Vec<(String, Result<Fetched>)> = stream::iter(ids)
        .map(|id| async move {
            let r = fetch_one(http, tok, account_id, &id).await;
            (id, r)
        })
        .buffer_unordered(8)
        .collect()
        .await;
    let mut up = Vec::new();
    let mut gone = Vec::new();
    for (id, r) in results {
        match r? {
            Fetched::Msg(m) => up.push(m),
            Fetched::Gone | Fetched::NotInInbox => gone.push(id),
        }
    }
    Ok((up, gone))
}

// ---------- actions ----------

async fn modify(http: &Client, tok: &str, id: &str, add: &[&str], remove: &[&str]) -> Result<()> {
    let r = http
        .post(format!("{BASE}/messages/{id}/modify"))
        .bearer_auth(tok)
        .json(&serde_json::json!({"addLabelIds": add, "removeLabelIds": remove}))
        .send()
        .await?;
    if !r.status().is_success() {
        bail!("gmail {}: {}", r.status(), r.text().await.unwrap_or_default());
    }
    Ok(())
}

pub async fn set_read(http: &Client, tok: &str, id: &str, read: bool) -> Result<()> {
    if read { modify(http, tok, id, &[], &["UNREAD"]).await } else { modify(http, tok, id, &["UNREAD"], &[]).await }
}

pub async fn archive(http: &Client, tok: &str, id: &str) -> Result<()> {
    modify(http, tok, id, &[], &["INBOX"]).await
}

pub async fn trash(http: &Client, tok: &str, id: &str) -> Result<()> {
    let r = http.post(format!("{BASE}/messages/{id}/trash")).bearer_auth(tok).send().await?;
    if !r.status().is_success() {
        bail!("gmail {}: {}", r.status(), r.text().await.unwrap_or_default());
    }
    Ok(())
}

pub fn build_rfc822(from: &str, d: &Draft) -> Result<Vec<u8>> {
    let mut b = MessageBuilder::new().from(from.to_string()).subject(d.subject.clone()).text_body(d.body.clone());
    for t in d.to.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
        b = b.to(t.to_string());
    }
    if let Some(r) = &d.reply_to {
        if !r.message_id_hdr.is_empty() {
            b = b.in_reply_to(r.message_id_hdr.trim_matches(['<', '>']).to_string());
            b = b.references(r.message_id_hdr.trim_matches(['<', '>']).to_string());
        }
    }
    Ok(b.write_to_vec()?)
}

pub async fn send(http: &Client, tok: &str, from: &str, d: &Draft) -> Result<()> {
    let raw = URL_SAFE_NO_PAD.encode(build_rfc822(from, d)?);
    let mut body = serde_json::json!({ "raw": raw });
    if let Some(r) = &d.reply_to {
        if !r.thread_id.is_empty() {
            body["threadId"] = r.thread_id.clone().into();
        }
    }
    let r = http.post(format!("{BASE}/messages/send")).bearer_auth(tok).json(&body).send().await?;
    if !r.status().is_success() {
        bail!("gmail {}: {}", r.status(), r.text().await.unwrap_or_default());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_message_with_encoded_headers() {
        let raw = "From: =?UTF-8?B?2LPZhNi32KfZhg==?= <a@b.com>\r\nTo: me@x.com\r\nSubject: =?UTF-8?Q?Your_code?=\r\nMessage-ID: <abc@b.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nYour code is 123456\r\n";
        let m = RawMsg {
            id: "1".into(),
            thread_id: "t".into(),
            labels: vec!["INBOX".into(), "UNREAD".into()],
            snippet: "Your code".into(),
            internal_date: "1700000000000".into(),
            size: 10,
            raw: Some(URL_SAFE_NO_PAD.encode(raw)),
        };
        let p = parse_raw("gmail:me", &m).unwrap();
        assert_eq!(p.from_name, "سلطان");
        assert_eq!(p.subject, "Your code");
        assert!(p.body.contains("123456"));
        assert!(p.unread);
        assert_eq!(p.date, 1_700_000_000);
        assert_eq!(p.message_id_hdr, "<abc@b.com>");
    }

    #[test]
    fn builds_reply_headers() {
        let d = Draft {
            account_id: "a".into(),
            to: "x@y.com, z@y.com".into(),
            subject: "Re: hi".into(),
            body: "yo".into(),
            reply_to: Some(crate::model::ReplyTo { remote_id: "1".into(), thread_id: "t".into(), message_id_hdr: "<abc@b.com>".into() }),
        };
        let raw = String::from_utf8(build_rfc822("me@x.com", &d).unwrap()).unwrap();
        assert!(raw.contains("In-Reply-To: <abc@b.com>"));
        assert!(raw.contains("x@y.com"));
    }
}
