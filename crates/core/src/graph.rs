//! Microsoft Graph (Outlook / Hotmail / M365). Incremental sync via inbox delta queries.

use anyhow::{bail, Result};
use chrono::DateTime;
use reqwest::Client;
use serde::Deserialize;

use crate::model::{now, Draft, Message};
use crate::provider::SyncResult;

const BASE: &str = "https://graph.microsoft.com/v1.0/me";
/// Max pages pulled per sync tick (initial sync continues next tick via the stored nextLink).
const MAX_PAGES: usize = 3;

#[derive(Deserialize)]
struct DeltaPage {
    #[serde(default)]
    value: Vec<Item>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
    #[serde(rename = "@odata.deltaLink")]
    delta: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(rename = "@removed")]
    removed: Option<serde_json::Value>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default, rename = "bodyPreview")]
    preview: Option<String>,
    #[serde(default)]
    body: Option<Body>,
    #[serde(default)]
    from: Option<Recipient>,
    #[serde(default, rename = "toRecipients")]
    to: Vec<Recipient>,
    #[serde(default, rename = "receivedDateTime")]
    received: Option<String>,
    #[serde(default, rename = "isRead")]
    is_read: Option<bool>,
    #[serde(default, rename = "conversationId")]
    conversation: Option<String>,
    #[serde(default, rename = "internetMessageId")]
    internet_id: Option<String>,
}
#[derive(Deserialize)]
struct Body {
    content: String,
}
#[derive(Deserialize)]
struct Recipient {
    #[serde(rename = "emailAddress")]
    email: Addr,
}
#[derive(Deserialize, Default)]
struct Addr {
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: String,
}

fn to_message(account_id: &str, it: Item) -> Message {
    let (from_name, from_addr) = it.from.map(|f| (f.email.name, f.email.address)).unwrap_or_default();
    let body = it.body.map(|b| b.content.trim().to_string()).unwrap_or_default();
    let bulk = crate::triage::is_bulk(&from_addr, &from_name, &body, false);
    Message {
        id: Message::local_id(account_id, &it.id),
        account_id: account_id.to_string(),
        remote_id: it.id,
        thread_id: it.conversation.unwrap_or_default(),
        message_id_hdr: it.internet_id.unwrap_or_default(),
        from_name,
        from_addr,
        to_addrs: it.to.iter().map(|r| r.email.address.clone()).collect::<Vec<_>>().join(", "),
        subject: it.subject.unwrap_or_default(),
        snippet: it.preview.unwrap_or_default(),
        body,
        date: it
            .received
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|d| d.timestamp())
            .unwrap_or_else(now),
        unread: !it.is_read.unwrap_or(true),
        bulk,
        snoozed_until: 0,
        ..Default::default()
    }
}

pub async fn sync(http: &Client, tok: &str, account_id: &str, state: Option<&str>) -> Result<SyncResult> {
    let mut url = match state {
        Some(s) => s.to_string(),
        None => {
            let since = chrono::Utc::now() - chrono::Duration::days(30);
            format!(
                "{BASE}/mailFolders/inbox/messages/delta?$select=id,subject,from,toRecipients,receivedDateTime,isRead,bodyPreview,body,conversationId,internetMessageId&$filter=receivedDateTime ge {}",
                since.format("%Y-%m-%dT%H:%M:%SZ")
            )
        }
    };
    let mut upserts = Vec::new();
    let mut removed = Vec::new();
    let mut new_state = url.clone();

    for _ in 0..MAX_PAGES {
        let r = http
            .get(&url)
            .bearer_auth(tok)
            .header("Prefer", "outlook.body-content-type=\"text\", odata.maxpagesize=40")
            .send()
            .await?;
        if r.status().as_u16() == 410 {
            // delta token expired -> restart
            return Box::pin(sync(http, tok, account_id, None)).await;
        }
        if !r.status().is_success() {
            bail!("graph {}: {}", r.status(), r.text().await.unwrap_or_default());
        }
        let page: DeltaPage = r.json().await?;
        for it in page.value {
            if it.removed.is_some() {
                removed.push(it.id);
            } else {
                upserts.push(to_message(account_id, it));
            }
        }
        if let Some(n) = page.next {
            new_state = n.clone();
            url = n;
            continue;
        }
        if let Some(d) = page.delta {
            new_state = d;
        }
        break;
    }
    Ok(SyncResult { upserts, removed, new_state })
}

async fn check(r: reqwest::Response) -> Result<()> {
    if !r.status().is_success() {
        bail!("graph {}: {}", r.status(), r.text().await.unwrap_or_default());
    }
    Ok(())
}

pub async fn set_read(http: &Client, tok: &str, id: &str, read: bool) -> Result<()> {
    check(http.patch(format!("{BASE}/messages/{id}")).bearer_auth(tok).json(&serde_json::json!({"isRead": read})).send().await?).await
}

pub async fn archive(http: &Client, tok: &str, id: &str) -> Result<()> {
    check(
        http.post(format!("{BASE}/messages/{id}/move"))
            .bearer_auth(tok)
            .json(&serde_json::json!({"destinationId": "archive"}))
            .send()
            .await?,
    )
    .await
}

pub async fn trash(http: &Client, tok: &str, id: &str) -> Result<()> {
    check(http.delete(format!("{BASE}/messages/{id}")).bearer_auth(tok).send().await?).await
}

pub async fn send(http: &Client, tok: &str, d: &Draft) -> Result<()> {
    if let Some(r) = &d.reply_to {
        return check(
            http.post(format!("{BASE}/messages/{}/reply", r.remote_id))
                .bearer_auth(tok)
                .json(&serde_json::json!({"comment": d.body}))
                .send()
                .await?,
        )
        .await;
    }
    let to: Vec<_> = d
        .to
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|a| serde_json::json!({"emailAddress": {"address": a}}))
        .collect();
    let body = serde_json::json!({
        "message": {
            "subject": d.subject,
            "body": {"contentType": "Text", "content": d.body},
            "toRecipients": to,
        },
        "saveToSentItems": true
    });
    check(http.post(format!("{BASE}/sendMail")).bearer_auth(tok).json(&body).send().await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_delta_item() {
        let j = r#"{"value":[
          {"id":"A1","subject":"Your code","bodyPreview":"123456","body":{"contentType":"text","content":" Your code is 123456 "},
           "from":{"emailAddress":{"name":"Microsoft","address":"no-reply@microsoft.com"}},"toRecipients":[{"emailAddress":{"name":"","address":"me@outlook.com"}}],
           "receivedDateTime":"2026-12-09T10:00:00Z","isRead":false,"conversationId":"C1","internetMessageId":"<x@y>"},
          {"id":"A2","@removed":{"reason":"deleted"}}],
          "@odata.deltaLink":"https://graph.microsoft.com/v1.0/me/...?$deltatoken=abc"}"#;
        let p: DeltaPage = serde_json::from_str(j).unwrap();
        assert!(p.delta.is_some());
        let mut it = p.value.into_iter();
        let m = to_message("outlook:me", it.next().unwrap());
        assert!(m.unread);
        assert_eq!(m.body, "Your code is 123456");
        assert_eq!(m.from_addr, "no-reply@microsoft.com");
        assert_eq!(m.date, 1_796_810_400);
        assert!(it.next().unwrap().removed.is_some());
    }
}
