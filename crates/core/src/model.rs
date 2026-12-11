use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    Gmail,
    Outlook,
}

impl Provider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provider::Gmail => "gmail",
            Provider::Outlook => "outlook",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "gmail" => Some(Provider::Gmail),
            "outlook" => Some(Provider::Outlook),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Provider::Gmail => "Gmail",
            Provider::Outlook => "Outlook",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// `gmail:me@gmail.com`
    pub id: String,
    pub provider: Provider,
    pub email: String,
}

impl Account {
    pub fn new(provider: Provider, email: &str) -> Self {
        Self { id: format!("{}:{}", provider.as_str(), email.to_lowercase()), provider, email: email.to_string() }
    }
}

/// A file that came with a message (saved to the cache folder when the mail is synced).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// where we saved it ("" if too big to keep)
    pub path: String,
}

impl Attachment {
    pub fn is_image(&self) -> bool {
        matches!(self.mime.as_str(), "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp")
    }
}

/// A calendar invitation found in the mail (.ics).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub location: String,
    pub organizer: String,
}

/// Everything about a message that isn't needed for the list view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extra {
    /// raw List-Unsubscribe header ("" if none)
    #[serde(default)]
    pub unsub: String,
    /// sender supports RFC 8058 one-click unsubscribe
    #[serde(default)]
    pub unsub_post: bool,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub invite: Option<Invite>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// `<account_id>/<remote_id>`
    pub id: String,
    pub account_id: String,
    pub remote_id: String,
    pub thread_id: String,
    /// RFC822 Message-ID header, used for threaded replies.
    pub message_id_hdr: String,
    pub from_name: String,
    pub from_addr: String,
    pub to_addrs: String,
    pub subject: String,
    pub snippet: String,
    pub body: String,
    /// unix seconds
    pub date: i64,
    pub unread: bool,
    /// automated / newsletter mail (goes to "Other")
    pub bulk: bool,
    /// unix seconds; > now means snoozed (hidden until then)
    pub snoozed_until: i64,
    /// pinned to the top of the list
    pub pinned: bool,
    /// thread muted: stays out of Important, no notifications
    pub muted: bool,
    pub extra: Extra,
}

impl Message {
    pub fn local_id(account_id: &str, remote_id: &str) -> String {
        format!("{account_id}/{remote_id}")
    }
    pub fn sender_display(&self) -> &str {
        if self.from_name.is_empty() { &self.from_addr } else { &self.from_name }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtpRow {
    pub msg_id: String,
    pub account_id: String,
    pub code: String,
    pub issuer: String,
    pub subject: String,
    /// unix seconds the mail arrived
    pub received: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReplyTo {
    pub remote_id: String,
    pub thread_id: String,
    pub message_id_hdr: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Draft {
    pub account_id: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    pub reply_to: Option<ReplyTo>,
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
