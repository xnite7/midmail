//! Mail that is waiting: undo-send (5s), scheduled send, and "remind me if no reply".
//! Persisted as JSON so a scheduled mail survives closing the app.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::Draft;

pub const UNDO_SECS: i64 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queued {
    pub id: u64,
    pub send_at: i64,
    /// true = user picked "send later", false = plain undo window
    pub scheduled: bool,
    pub draft: Draft,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reminder {
    pub id: u64,
    pub account_id: String,
    /// who we expect to answer
    pub addr: String,
    pub subject: String,
    pub since: i64,
    pub remind_at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Outbox {
    next_id: u64,
    pub queued: Vec<Queued>,
    pub reminders: Vec<Reminder>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Outbox {
    pub fn load(path: PathBuf) -> Self {
        let mut o: Outbox = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        o.path = Some(path);
        o
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            if let Ok(s) = serde_json::to_string(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Hold a draft; it goes out at `send_at`. Returns the id (for Undo).
    pub fn queue(&mut self, draft: Draft, send_at: i64, scheduled: bool) -> u64 {
        let id = self.id();
        self.queued.push(Queued { id, send_at, scheduled, draft });
        self.save();
        id
    }

    /// Take a queued mail back (Undo, or cancelling a scheduled send). Returns the draft so it can reopen.
    pub fn cancel(&mut self, id: u64) -> Option<Draft> {
        let i = self.queued.iter().position(|q| q.id == id)?;
        let q = self.queued.remove(i);
        self.save();
        Some(q.draft)
    }

    /// Everything whose time has come (removed from the queue).
    pub fn take_due(&mut self, now: i64) -> Vec<Draft> {
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queued).into_iter().partition(|q| q.send_at <= now);
        self.queued = rest;
        if !due.is_empty() {
            self.save();
        }
        due.into_iter().map(|q| q.draft).collect()
    }

    pub fn scheduled(&self) -> impl Iterator<Item = &Queued> {
        self.queued.iter().filter(|q| q.scheduled)
    }

    pub fn add_reminder(&mut self, account_id: &str, addr: &str, subject: &str, since: i64, remind_at: i64) -> u64 {
        let id = self.id();
        self.reminders.push(Reminder { id, account_id: account_id.into(), addr: addr.into(), subject: subject.into(), since, remind_at });
        self.save();
        id
    }

    /// Reminders whose time has come. `replied(r)` says whether the person already answered;
    /// those are dropped silently, the rest are returned (and removed) so the UI can nag.
    pub fn take_due_reminders(&mut self, now: i64, replied: impl Fn(&Reminder) -> bool) -> Vec<Reminder> {
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reminders).into_iter().partition(|r| r.remind_at <= now);
        self.reminders = rest;
        if !due.is_empty() {
            self.save();
        }
        due.into_iter().filter(|r| !replied(r)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Draft {
        Draft { account_id: "a".into(), to: "x@y.com".into(), subject: s.into(), body: "hi".into(), reply_to: None }
    }

    #[test]
    fn undo_window() {
        let mut o = Outbox::default();
        let id = o.queue(d("one"), 105, false);
        assert!(o.take_due(100).is_empty());
        assert_eq!(o.cancel(id).unwrap().subject, "one");
        assert!(o.take_due(200).is_empty());
        o.queue(d("two"), 105, false);
        o.queue(d("later"), 900, true);
        let due = o.take_due(110);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].subject, "two");
        assert_eq!(o.scheduled().count(), 1);
    }

    #[test]
    fn survives_restart() {
        let p = std::env::temp_dir().join(format!("mm-outbox-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        {
            let mut o = Outbox::load(p.clone());
            o.queue(d("sched"), 5000, true);
            o.add_reminder("a", "bob@x.com", "Quote", 10, 20);
        }
        let mut o = Outbox::load(p.clone());
        assert_eq!(o.queued.len(), 1);
        assert_eq!(o.reminders.len(), 1);
        let ids = o.queue(d("next"), 1, false);
        assert!(ids > 1, "ids keep counting after reload");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn reminders_skip_replied() {
        let mut o = Outbox::default();
        o.add_reminder("a", "bob@x.com", "A", 0, 10);
        o.add_reminder("a", "amy@x.com", "B", 0, 10);
        o.add_reminder("a", "later@x.com", "C", 0, 999);
        let due = o.take_due_reminders(50, |r| r.addr == "bob@x.com");
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].addr, "amy@x.com");
        assert_eq!(o.reminders.len(), 1);
    }
}
