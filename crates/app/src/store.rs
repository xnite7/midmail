//! Shared UI state. Both the main window and the desktop widget observe this one entity,
//! so they can never disagree about unread counts or the current code.

use std::sync::Arc;

use gpui_kit::*;
use midmail_core::prefs::Prefs;
use midmail_core::{now, Account, Counts, Db, Engine, Event, Filter, Message, OtpRow, View, OTP_MAX_AGE_SECS};

use crate::util;

/// What just arrived (shown in the widget's toast).
#[derive(Clone)]
pub enum Alert {
    Mail(Message),
    Code(OtpRow),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortBy {
    Date,
    From,
    Subject,
}

pub struct Store {
    pub engine: Arc<Engine>,
    pub db: Db,
    pub accounts: Vec<Account>,
    pub filter: Filter,
    /// list shown in the main window
    pub messages: Vec<Message>,
    /// column sort (Date newest-first by default, pinned on top)
    pub sort: (SortBy, bool),
    /// a newer build is unpacked and waiting for a restart
    pub update_ready: Option<u64>,
    refetched: std::collections::HashSet<String>,
    /// newest unread *Important* mail across accounts (widget)
    pub recent_unread: Vec<Message>,
    pub counts: Counts,
    /// Important unread (what the widget headline shows)
    pub unread_total: u32,
    pub otps: Vec<OtpRow>,
    pub selected: Option<Message>,
    pub status: Option<String>,
    pub notifications: bool,
    last_snooze_check: i64,
    /// bumps when something worth a glance arrives (new mail from a person, or a code): the widget pops open
    pub alert_seq: u64,
    pub last_alert: Option<Alert>,
    pub prefs: Prefs,
    pub outbox: midmail_core::outbox::Outbox,
    pub signatures: std::collections::HashMap<String, String>,
    /// "no reply from X" nudges waiting to be shown
    pub reminder_msgs: Vec<String>,
    /// widget list: unread first, then newest
    pub recent: Vec<Message>,
    /// bumps when a code was copied (hotkey or button) so alerts can say so
    pub copied_seq: u64,
    /// waiting for a sign-in to finish (drives the intro animation)
    pub connecting: bool,
    /// bumps when an account was added (plays the intro again)
    pub account_seq: u64,
    logo_tried: std::collections::HashSet<String>,
}

impl Store {
    pub fn new(engine: Arc<Engine>) -> Self {
        let db = engine.db().clone();
        let notifications = engine.config().notifications;
        let mut s = Self {
            engine,
            logo_tried: Default::default(),
            alert_seq: 0,
            last_alert: None,
            prefs: Prefs::load(),
            outbox: midmail_core::outbox::Outbox::load(midmail_core::paths::data_dir().join("outbox.json")),
            signatures: midmail_core::signatures::load(),
            reminder_msgs: vec![],
            sort: (SortBy::Date, true),
            update_ready: None,
            refetched: Default::default(),
            recent: vec![],
            copied_seq: 0,
            connecting: false,
            account_seq: 0,
            db,
            accounts: vec![],
            filter: Filter::default(),
            messages: vec![],
            recent_unread: vec![],
            counts: Counts::default(),
            unread_total: 0,
            otps: vec![],
            selected: None,
            status: None,
            notifications,
            last_snooze_check: now(),
        };
        s.reload_data();
        s
    }

    /// Re-query SQLite. Cheap (indexed, bodies excluded) so it is fine on the UI thread.
    pub fn reload_data(&mut self) {
        self.accounts = self.db.accounts().unwrap_or_default();
        self.messages = self.db.list_messages(&self.filter, 300).unwrap_or_default();
        self.apply_sort();
        self.recent_unread = self.db.recent_important_unread(6).unwrap_or_default();
        self.recent = self.db.recent_important(8).unwrap_or_default();
        self.counts = self.db.counts(self.filter.account.as_deref()).unwrap_or_default();
        self.unread_total = self.db.counts(None).map(|c| c.important_unread).unwrap_or(0);
        self.otps = self.db.fresh_otps(OTP_MAX_AGE_SECS, 3).unwrap_or_default();
        if let Some(sel) = &self.selected {
            self.selected = self.db.get_message(&sel.id).ok().flatten();
        }
        // snoozes that just expired resurface on top; tell the user once
        let t = now();
        if let Ok(due) = self.db.due_snoozes(self.last_snooze_check, t) {
            if self.notifications {
                for m in due.iter().take(3) {
                    util::notify(format!("Back: {}", m.sender_display()), m.subject.clone());
                }
            }
        }
        self.last_snooze_check = t;
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_data();
        self.fetch_missing_logos(cx);
        cx.notify();
    }

    /// Ask for the logo of every company in the visible list (once each).
    fn fetch_missing_logos(&mut self, cx: &mut Context<Self>) {
        let mut wanted = vec![];
        for m in &self.messages {
            let d = match midmail_core::logo::classify(&m.from_name, &m.from_addr, m.bulk) {
                midmail_core::logo::Sender::Brand(_, d) | midmail_core::logo::Sender::Bot(d) => d,
                _ => continue,
            };
            if midmail_core::logo::cached(&d).is_none() && !midmail_core::logo::known_missing(&d) && self.logo_tried.insert(d.clone()) {
                wanted.push(d);
            }
        }
        for d in wanted.into_iter().take(12) {
            let rx = self.engine.fetch_logo(d);
            cx.spawn(async move |this, cx| {
                if rx.await.unwrap_or(false) {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }
    }

    pub fn apply(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Synced { new_unread, .. } => {
                self.status = None;
                self.reload_data();
                if let Some(m) = new_unread.iter().find(|m| !m.bulk) {
                    self.alert_seq += 1;
                    self.last_alert = Some(Alert::Mail(m.clone()));
                }
                if self.notifications {
                    // only people are worth a ping; bots stay quiet in "Other"
                    for m in new_unread.iter().filter(|m| !m.bulk).take(3) {
                        util::notify(m.sender_display().to_string(), m.subject.clone());
                    }
                }
            }
            Event::Otp(o) => {
                self.reload_data();
                self.alert_seq += 1;
                self.last_alert = Some(Alert::Code(o.clone()));
                if self.notifications {
                    util::notify(format!("{} code: {}", o.issuer, o.code), "Fill it from the Chrome extension, or copy from the widget".into());
                }
            }
            Event::AccountAdded(_) => {
                self.connecting = false;
                self.account_seq += 1;
                self.reload_data();
            }
            Event::AccountRemoved(_) => self.reload_data(),
            Event::Error { msg, .. } => {
                self.connecting = false;
                self.status = Some(msg)
            }
            Event::Info(m) => self.status = Some(m),
        }
        cx.notify();
    }

    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        f(&mut self.prefs);
        self.prefs.save();
        cx.notify();
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Ok(Some(m)) = self.db.get_message(id) {
            if m.unread {
                self.engine.mark_read(&m, true);
            }
            // mail saved by older builds lost its links: grab a fresh copy once
            let stale = m.account_id.starts_with("gmail:") && !m.body.starts_with(midmail_core::html::FORMATTED) && self.refetched.insert(m.id.clone());
            if stale {
                let rx = self.engine.refetch(&m);
                cx.spawn(async move |this, cx| {
                    if let Ok(Some(fresh)) = rx.await {
                        let _ = this.update(cx, |s, cx| {
                            if s.selected.as_ref().is_some_and(|x| x.id == fresh.id) {
                                s.selected = Some(Message { unread: false, ..fresh });
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            self.selected = Some(Message { unread: false, ..m });
            self.reload_data();
            cx.notify();
        }
    }

    pub fn set_view(&mut self, v: View, cx: &mut Context<Self>) {
        self.filter.view = v;
        self.reload(cx);
    }

    pub fn set_account(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        self.filter.account = account;
        self.reload(cx);
    }

    /// All inboxes -> account 1 -> account 2 -> ... -> All inboxes
    pub fn cycle_account(&mut self, cx: &mut Context<Self>) {
        let next = match &self.filter.account {
            None => self.accounts.first().map(|a| a.id.clone()),
            Some(cur) => {
                let i = self.accounts.iter().position(|a| &a.id == cur);
                i.and_then(|i| self.accounts.get(i + 1)).map(|a| a.id.clone())
            }
        };
        self.set_account(next, cx);
    }

    pub fn set_query(&mut self, q: String, cx: &mut Context<Self>) {
        self.filter.query = q;
        self.reload(cx);
    }

    pub fn toggle_unread_only(&mut self, cx: &mut Context<Self>) {
        self.filter.unread_only = !self.filter.unread_only;
        self.reload(cx);
    }

    pub fn snooze(&mut self, m: &Message, until: i64, cx: &mut Context<Self>) {
        self.engine.snooze(m, until);
        if self.selected.as_ref().map(|s| s.id == m.id).unwrap_or(false) {
            self.selected = None;
        }
        self.reload(cx);
    }

    pub fn unsnooze(&mut self, m: &Message, cx: &mut Context<Self>) {
        self.engine.unsnooze(m);
        self.reload(cx);
    }

    pub fn pin(&mut self, m: &Message, on: bool, cx: &mut Context<Self>) {
        self.engine.set_pinned(m, on);
        if let Some(sel) = self.selected.as_mut().filter(|s| s.id == m.id) {
            sel.pinned = on;
        }
        self.reload(cx);
    }

    pub fn mute(&mut self, m: &Message, on: bool, cx: &mut Context<Self>) {
        self.engine.set_muted(m, on);
        if let Some(sel) = self.selected.as_mut().filter(|s| s.id == m.id) {
            sel.muted = on;
        }
        self.reload(cx);
    }

    /// Hold a draft for `delay` seconds (undo window or scheduled). Returns the id for Undo.
    pub fn queue_send(&mut self, d: midmail_core::Draft, delay: i64, scheduled: bool) -> u64 {
        self.outbox.queue(d, now() + delay, scheduled)
    }

    pub fn cancel_queued(&mut self, id: u64) -> Option<midmail_core::Draft> {
        self.outbox.cancel(id)
    }

    /// Called every second: send what is due, nag about unanswered mail.
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        let t = now();
        for d in self.outbox.take_due(t) {
            self.engine.send(d);
        }
        if !self.outbox.reminders.is_empty() {
            let db = self.db.clone();
            let due = self.outbox.take_due_reminders(t, |r| db.has_reply_from(&r.account_id, &r.addr, r.since).unwrap_or(false));
            for r in due {
                self.reminder_msgs.push(format!("No reply from {} yet: {}", r.addr, r.subject));
            }
            if !self.reminder_msgs.is_empty() {
                cx.notify();
            }
        }
    }

    /// Copy the newest fresh code (Ctrl+Alt+C or the copy button). Returns it.
    pub fn copy_latest_code(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let code = self.otps.first()?.code.clone();
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(code.clone()));
        self.copied_seq += 1;
        cx.notify();
        Some(code)
    }

    fn apply_sort(&mut self) {
        let (by, desc) = self.sort;
        if by == SortBy::Date && desc {
            return; // the database already gives newest first with pins on top
        }
        let key = |m: &Message| match by {
            SortBy::Date => String::new(),
            SortBy::From => m.sender_display().to_lowercase(),
            SortBy::Subject => m.subject.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase(),
        };
        self.messages.sort_by(|a, b| {
            let o = if by == SortBy::Date { a.date.cmp(&b.date) } else { key(a).cmp(&key(b)).then(b.date.cmp(&a.date)) };
            if desc { o.reverse() } else { o }
        });
    }

    /// Click a column title: sort by it; click again to flip.
    pub fn sort_by(&mut self, by: SortBy, cx: &mut Context<Self>) {
        self.sort = if self.sort.0 == by { (by, !self.sort.1) } else { (by, by == SortBy::Date) };
        self.reload_data();
        cx.notify();
    }

    pub fn signature(&self, account_id: &str) -> String {
        self.signatures.get(account_id).cloned().unwrap_or_default()
    }

    pub fn set_signature(&mut self, account_id: &str, text: String) {
        self.signatures.insert(account_id.to_string(), text);
        midmail_core::signatures::save(&self.signatures);
    }

    pub fn account_label(&self, id: &str) -> String {
        self.accounts.iter().find(|a| a.id == id).map(|a| a.email.clone()).unwrap_or_default()
    }

    /// Short chip text for the account switcher.
    pub fn account_chip(&self) -> String {
        match &self.filter.account {
            None => "All inboxes".into(),
            Some(id) => self.account_label(id).split('@').next().unwrap_or("").to_string(),
        }
    }
}
