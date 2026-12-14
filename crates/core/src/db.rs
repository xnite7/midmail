//! SQLite cache. WAL mode so the UI, the widget and the native-messaging host can all read while sync writes.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use crate::model::{Account, Message, OtpRow, Provider};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Important = 0,
    Other = 1,
    Snoozed = 2,
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub account: Option<String>,
    pub unread_only: bool,
    pub query: String,
    pub view: View,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub important_unread: u32,
    pub other_unread: u32,
    pub snoozed: u32,
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 3000;
CREATE TABLE IF NOT EXISTS accounts(
  id TEXT PRIMARY KEY, provider TEXT NOT NULL, email TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS state(
  account_id TEXT PRIMARY KEY, value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages(
  id TEXT PRIMARY KEY, account_id TEXT NOT NULL, remote_id TEXT NOT NULL,
  thread_id TEXT NOT NULL DEFAULT '', message_id_hdr TEXT NOT NULL DEFAULT '',
  from_name TEXT NOT NULL, from_addr TEXT NOT NULL, to_addrs TEXT NOT NULL DEFAULT '',
  subject TEXT NOT NULL, snippet TEXT NOT NULL, body TEXT NOT NULL,
  date INTEGER NOT NULL, unread INTEGER NOT NULL,
  bulk INTEGER NOT NULL DEFAULT 0, snoozed_until INTEGER NOT NULL DEFAULT 0,
  pinned INTEGER NOT NULL DEFAULT 0, muted INTEGER NOT NULL DEFAULT 0, extra TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS idx_msg_date ON messages(date DESC);
CREATE INDEX IF NOT EXISTS idx_msg_acc ON messages(account_id, date DESC);
CREATE TABLE IF NOT EXISTS otps(
  msg_id TEXT PRIMARY KEY, account_id TEXT NOT NULL, code TEXT NOT NULL, issuer TEXT NOT NULL,
  subject TEXT NOT NULL, received INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_otp_recv ON otps(received DESC);
CREATE TABLE IF NOT EXISTS muted_threads (account_id TEXT NOT NULL, thread_id TEXT NOT NULL, PRIMARY KEY(account_id, thread_id));
"#;

fn row_to_message(r: &rusqlite::Row) -> rusqlite::Result<Message> {
    Ok(Message {
        id: r.get(0)?,
        account_id: r.get(1)?,
        remote_id: r.get(2)?,
        thread_id: r.get(3)?,
        message_id_hdr: r.get(4)?,
        from_name: r.get(5)?,
        from_addr: r.get(6)?,
        to_addrs: r.get(7)?,
        subject: r.get::<_, String>(8)?.split_whitespace().collect::<Vec<_>>().join(" "),
        snippet: crate::html::decode_entities(&r.get::<_, String>(9)?),
        body: r.get(10)?,
        date: r.get(11)?,
        unread: r.get::<_, i64>(12)? != 0,
        bulk: r.get::<_, i64>(13)? != 0,
        snoozed_until: r.get(14)?,
        pinned: r.get::<_, i64>(15)? != 0,
        muted: r.get::<_, i64>(16)? != 0,
        extra: serde_json::from_str(&r.get::<_, String>(17)?).unwrap_or_default(),
    })
}

const MSG_COLS: &str =
    "id,account_id,remote_id,thread_id,message_id_hdr,from_name,from_addr,to_addrs,subject,snippet,body,date,unread,bulk,snoozed_until,pinned,muted,extra";
/// List queries skip the (potentially large) body; `get_message` loads it on demand.
const MSG_COLS_LIST: &str =
    "id,account_id,remote_id,thread_id,message_id_hdr,from_name,from_addr,to_addrs,subject,snippet,'' AS body,date,unread,bulk,snoozed_until,pinned,muted,extra";

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        // migrations for databases created by v0.1
        let added_bulk = conn.execute("ALTER TABLE messages ADD COLUMN bulk INTEGER NOT NULL DEFAULT 0", []).is_ok();
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN snoozed_until INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN muted INTEGER NOT NULL DEFAULT 0", []);
        let _ = conn.execute("ALTER TABLE messages ADD COLUMN extra TEXT NOT NULL DEFAULT '{}'", []);
        if added_bulk {
            Self::reclassify(&conn)?;
        }
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    /// One-time pass after the `bulk` column is introduced: sort the already-cached mail into Important / Other.
    fn reclassify(conn: &Connection) -> Result<()> {
        let rows: Vec<(String, String, String, String)> = {
            let mut st = conn.prepare("SELECT id, from_addr, from_name, body FROM messages")?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            it.collect::<Result<_, _>>()?
        };
        for (id, addr, name, body) in rows {
            if crate::triage::is_bulk(&addr, &name, &body, false) {
                conn.execute("UPDATE messages SET bulk=1 WHERE id=?1", params![id])?;
            }
        }
        Ok(())
    }

    /// Read-only handle for the native-messaging host (never blocks sync).
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(1500))?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    // ---- accounts ----
    pub fn upsert_account(&self, a: &Account) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO accounts(id,provider,email) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET email=excluded.email",
            params![a.id, a.provider.as_str(), a.email],
        )?;
        Ok(())
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id,provider,email FROM accounts ORDER BY rowid")?;
        let rows = st.query_map([], |r| {
            let p: String = r.get(1)?;
            Ok(Account { id: r.get(0)?, provider: Provider::parse(&p).unwrap_or(Provider::Gmail), email: r.get(2)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn remove_account(&self, id: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        for t in ["messages", "otps", "state"] {
            c.execute(&format!("DELETE FROM {t} WHERE account_id=?1"), params![id])?;
        }
        c.execute("DELETE FROM accounts WHERE id=?1", params![id])?;
        Ok(())
    }

    // ---- sync state ----
    pub fn get_state(&self, account_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT value FROM state WHERE account_id=?1", params![account_id], |r| r.get(0))
            .optional()?)
    }
    pub fn set_state(&self, account_id: &str, v: Option<&str>) -> Result<()> {
        let c = self.conn.lock().unwrap();
        match v {
            Some(v) => c.execute(
                "INSERT INTO state(account_id,value) VALUES(?1,?2) ON CONFLICT(account_id) DO UPDATE SET value=excluded.value",
                params![account_id, v],
            )?,
            None => c.execute("DELETE FROM state WHERE account_id=?1", params![account_id])?,
        };
        Ok(())
    }

    // ---- messages ----
    /// Returns true if the message was not in the DB before.
    pub fn upsert_message(&self, m: &Message) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        let existed: bool = c
            .query_row("SELECT 1 FROM messages WHERE id=?1", params![m.id], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        c.execute(
            "INSERT INTO messages(id,account_id,remote_id,thread_id,message_id_hdr,from_name,from_addr,to_addrs,subject,snippet,body,date,unread,bulk,extra,muted)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,
               EXISTS(SELECT 1 FROM muted_threads WHERE account_id=?2 AND thread_id=?4 AND ?4<>''))
             ON CONFLICT(id) DO UPDATE SET unread=excluded.unread, bulk=excluded.bulk, subject=excluded.subject, snippet=excluded.snippet,
               body=CASE WHEN excluded.body<>'' THEN excluded.body ELSE messages.body END,
               extra=CASE WHEN excluded.extra<>'{}' THEN excluded.extra ELSE messages.extra END",
            params![
                m.id, m.account_id, m.remote_id, m.thread_id, m.message_id_hdr, m.from_name, m.from_addr,
                m.to_addrs, m.subject, m.snippet, m.body, m.date, m.unread as i64, m.bulk as i64,
                serde_json::to_string(&m.extra).unwrap_or_else(|_| "{}".into())
            ],
        )?;
        Ok(!existed)
    }

    pub fn delete_remote(&self, account_id: &str, remote_id: &str) -> Result<()> {
        let id = Message::local_id(account_id, remote_id);
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM messages WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn set_unread(&self, id: &str, unread: bool) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE messages SET unread=?2 WHERE id=?1", params![id, unread as i64])?;
        Ok(())
    }

    pub fn get_message(&self, id: &str) -> Result<Option<Message>> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row(&format!("SELECT {MSG_COLS} FROM messages WHERE id=?1"), params![id], row_to_message)
            .optional()?)
    }

    /// Filtered list for the main window. Searching ignores the tab (finds everything not snoozed).
    pub fn list_messages(&self, f: &Filter, limit: usize) -> Result<Vec<Message>> {
        let now = crate::model::now();
        let c = self.conn.lock().unwrap();
        let q = format!("%{}%", f.query.replace('%', ""));
        let searching = !f.query.trim().is_empty();
        // view: 0 important, 1 other, 2 snoozed, -1 any (search)
        let view: i64 = if searching { -1 } else { f.view as i64 };
        let order = if view == 2 { "snoozed_until ASC" } else { "pinned DESC, MAX(date, snoozed_until) DESC" };
        let sql = format!(
            "SELECT {MSG_COLS_LIST} FROM messages WHERE (?1 IS NULL OR account_id=?1) AND (?2=0 OR unread=1)
             AND (?3='%%' OR subject LIKE ?3 OR from_name LIKE ?3 OR from_addr LIKE ?3 OR snippet LIKE ?3)
             AND CASE ?4
                   WHEN 0 THEN bulk=0 AND muted=0 AND snoozed_until<=?5
                   WHEN 1 THEN (bulk=1 OR muted=1) AND snoozed_until<=?5
                   WHEN 2 THEN snoozed_until>?5
                   ELSE snoozed_until<=?5 END
             ORDER BY {order} LIMIT ?6"
        );
        let mut st = c.prepare_cached(&sql)?;
        let rows = st.query_map(
            params![f.account.as_deref(), f.unread_only as i64, q, view, now, limit as i64],
            row_to_message,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn unread_count(&self, account: Option<&str>) -> Result<u32> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM messages WHERE unread=1 AND snoozed_until<=?2 AND (?1 IS NULL OR account_id=?1)",
            params![account, crate::model::now()],
            |r| r.get::<_, i64>(0),
        )? as u32)
    }

    /// Badge numbers for the three views.
    pub fn counts(&self, account: Option<&str>) -> Result<Counts> {
        let now = crate::model::now();
        let c = self.conn.lock().unwrap();
        let one = |sql: &str| -> rusqlite::Result<u32> {
            Ok(c.query_row(sql, params![account, now], |r| r.get::<_, i64>(0))? as u32)
        };
        Ok(Counts {
            important_unread: one("SELECT COUNT(*) FROM messages WHERE unread=1 AND bulk=0 AND muted=0 AND snoozed_until<=?2 AND (?1 IS NULL OR account_id=?1)")?,
            other_unread: one("SELECT COUNT(*) FROM messages WHERE unread=1 AND (bulk=1 OR muted=1) AND snoozed_until<=?2 AND (?1 IS NULL OR account_id=?1)")?,
            snoozed: one("SELECT COUNT(*) FROM messages WHERE snoozed_until>?2 AND (?1 IS NULL OR account_id=?1)")?,
        })
    }

    /// Newest unread "Important" mail across accounts (desktop widget).
    /// Latest Important mail for the widget: unread first, then newest.
    pub fn recent_important(&self, limit: usize) -> Result<Vec<Message>> {
        let now = crate::now();
        let c = self.conn.lock().unwrap();
        let sql = format!("SELECT {MSG_COLS_LIST} FROM messages WHERE bulk=0 AND muted=0 AND snoozed_until<=?1 ORDER BY unread DESC, date DESC LIMIT ?2");
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(params![now, limit as i64], row_to_message)?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn recent_important_unread(&self, limit: usize) -> Result<Vec<Message>> {
        let now = crate::model::now();
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(&format!(
            "SELECT {MSG_COLS_LIST} FROM messages WHERE unread=1 AND bulk=0 AND muted=0 AND snoozed_until<=?1 ORDER BY MAX(date, snoozed_until) DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![now, limit as i64], row_to_message)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---- pin / mute ----
    pub fn set_pinned(&self, id: &str, on: bool) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE messages SET pinned=?2 WHERE id=?1", params![id, on as i64])?;
        Ok(())
    }

    /// Mute (or unmute) a whole conversation, including mail that arrives later.
    pub fn set_thread_muted(&self, account_id: &str, thread_id: &str, message_id: &str, on: bool) -> Result<()> {
        let c = self.conn.lock().unwrap();
        if thread_id.is_empty() {
            c.execute("UPDATE messages SET muted=?2 WHERE id=?1", params![message_id, on as i64])?;
            return Ok(());
        }
        c.execute("UPDATE messages SET muted=?3 WHERE account_id=?1 AND thread_id=?2", params![account_id, thread_id, on as i64])?;
        if on {
            c.execute("INSERT OR IGNORE INTO muted_threads(account_id,thread_id) VALUES(?1,?2)", params![account_id, thread_id])?;
        } else {
            c.execute("DELETE FROM muted_threads WHERE account_id=?1 AND thread_id=?2", params![account_id, thread_id])?;
        }
        Ok(())
    }

    /// Did `addr` write to us at or after `since`? (used by "remind me if no reply")
    pub fn has_reply_from(&self, account_id: &str, addr: &str, since: i64) -> Result<bool> {
        let n: i64 = self.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM messages WHERE account_id=?1 AND lower(from_addr)=lower(?2) AND date>=?3",
            params![account_id, addr, since],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    // ---- snooze ----
    pub fn snooze(&self, id: &str, until: i64) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE messages SET snoozed_until=?2 WHERE id=?1", params![id, until])?;
        Ok(())
    }

    /// Messages whose snooze expired in (since, now] — they resurface at the top; the UI notifies once.
    pub fn due_snoozes(&self, since: i64, now: i64) -> Result<Vec<Message>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(&format!(
            "SELECT {MSG_COLS_LIST} FROM messages WHERE snoozed_until>?1 AND snoozed_until<=?2 ORDER BY snoozed_until"
        ))?;
        let rows = st.query_map(params![since, now], row_to_message)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Keep the cache small & fast: newest `keep` messages per account.
    pub fn prune(&self, account_id: &str, keep: usize) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "DELETE FROM messages WHERE account_id=?1 AND id NOT IN
             (SELECT id FROM messages WHERE account_id=?1 ORDER BY date DESC LIMIT ?2)",
            params![account_id, keep as i64],
        )?;
        Ok(())
    }

    // ---- otps ----
    pub fn record_otp(&self, o: &OtpRow) -> Result<bool> {
        let n = self.conn.lock().unwrap().execute(
            "INSERT OR IGNORE INTO otps(msg_id,account_id,code,issuer,subject,received) VALUES(?1,?2,?3,?4,?5,?6)",
            params![o.msg_id, o.account_id, o.code, o.issuer, o.subject, o.received],
        )?;
        Ok(n > 0)
    }

    /// Unused codes newer than `max_age_secs`, newest first.
    pub fn fresh_otps(&self, max_age_secs: i64, limit: usize) -> Result<Vec<OtpRow>> {
        let cutoff = crate::model::now() - max_age_secs;
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(
            "SELECT msg_id,account_id,code,issuer,subject,received FROM otps
             WHERE received>=?1 AND used=0 ORDER BY received DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![cutoff, limit as i64], |r| {
            Ok(OtpRow {
                msg_id: r.get(0)?,
                account_id: r.get(1)?,
                code: r.get(2)?,
                issuer: r.get(3)?,
                subject: r.get(4)?,
                received: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn mark_otp_used(&self, msg_id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE otps SET used=1 WHERE msg_id=?1", params![msg_id])?;
        Ok(())
    }

    /// Cheap change detector for UI polling (changes on every write by any connection).
    pub fn data_version(&self) -> i64 {
        self.conn
            .lock()
            .unwrap()
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, unread: bool, date: i64) -> Message {
        Message {
            id: format!("a/{id}"),
            account_id: "a".into(),
            remote_id: id.into(),
            thread_id: "t".into(),
            message_id_hdr: "".into(),
            from_name: "Bob".into(),
            from_addr: "bob@x.com".into(),
            to_addrs: "me@x.com".into(),
            subject: format!("subj {id}"),
            snippet: "snip".into(),
            body: "body".into(),
            date,
            unread,
            bulk: false,
            snoozed_until: 0,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_list_unread() {
        let db = Db::open_memory().unwrap();
        assert!(db.upsert_message(&msg("1", true, 10)).unwrap());
        assert!(!db.upsert_message(&msg("1", false, 10)).unwrap());
        assert!(db.upsert_message(&msg("2", true, 20)).unwrap());
        assert_eq!(db.unread_count(None).unwrap(), 1);
        let all = Filter::default();
        let l = db.list_messages(&all, 10).unwrap();
        assert_eq!(l[0].remote_id, "2");
        let q = Filter { query: "subj 1".into(), ..Default::default() };
        assert_eq!(db.list_messages(&q, 10).unwrap().len(), 1);
        db.delete_remote("a", "2").unwrap();
        assert_eq!(db.list_messages(&all, 10).unwrap().len(), 1);
    }

    #[test]
    fn otp_freshness() {
        let db = Db::open_memory().unwrap();
        let now = crate::model::now();
        let o = |id: &str, age: i64| OtpRow {
            msg_id: id.into(), account_id: "a".into(), code: "111111".into(), issuer: "X".into(), subject: "s".into(), received: now - age,
        };
        assert!(db.record_otp(&o("m1", 30)).unwrap());
        assert!(!db.record_otp(&o("m1", 30)).unwrap());
        db.record_otp(&o("m2", 5000)).unwrap();
        let f = db.fresh_otps(900, 5).unwrap();
        assert_eq!(f.len(), 1);
        db.mark_otp_used("m1").unwrap();
        assert!(db.fresh_otps(900, 5).unwrap().is_empty());
    }

    #[test]
    fn prune_keeps_newest() {
        let db = Db::open_memory().unwrap();
        for i in 0..10 {
            db.upsert_message(&msg(&i.to_string(), false, i)).unwrap();
        }
        db.prune("a", 3).unwrap();
        let l = db.list_messages(&Filter::default(), 50).unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].remote_id, "9");
    }

    #[test]
    fn split_and_snooze() {
        let db = Db::open_memory().unwrap();
        let now = crate::model::now();
        let mut person = msg("p", true, now - 100);
        let mut bot = msg("b", true, now - 50);
        bot.bulk = true;
        person.from_name = "Omar".into();
        db.upsert_message(&person).unwrap();
        db.upsert_message(&bot).unwrap();

        let imp = Filter { view: View::Important, ..Default::default() };
        let oth = Filter { view: View::Other, ..Default::default() };
        let snz = Filter { view: View::Snoozed, ..Default::default() };
        assert_eq!(db.list_messages(&imp, 10).unwrap().len(), 1);
        assert_eq!(db.list_messages(&oth, 10).unwrap().len(), 1);
        let c = db.counts(None).unwrap();
        assert_eq!((c.important_unread, c.other_unread, c.snoozed), (1, 1, 0));

        // snooze the person: leaves Important, shows in Snoozed, unread badge drops
        db.snooze("a/p", now + 3600).unwrap();
        assert!(db.list_messages(&imp, 10).unwrap().is_empty());
        assert_eq!(db.list_messages(&snz, 10).unwrap().len(), 1);
        let c = db.counts(None).unwrap();
        assert_eq!((c.important_unread, c.snoozed), (0, 1));
        // re-ingest (sync) must not wipe the snooze
        db.upsert_message(&person).unwrap();
        assert_eq!(db.counts(None).unwrap().snoozed, 1);
        // search ignores tabs but never shows snoozed
        let s = Filter { query: "subj".into(), ..Default::default() };
        assert_eq!(db.list_messages(&s, 10).unwrap().len(), 1);

        // expired snooze resurfaces at the top
        db.snooze("a/p", now - 5).unwrap();
        let l = db.list_messages(&imp, 10).unwrap();
        assert_eq!(l[0].remote_id, "p");
        let due = db.due_snoozes(now - 60, now).unwrap();
        assert_eq!(due.len(), 1);
        assert!(db.due_snoozes(now, now + 10).unwrap().is_empty());
    }

    #[test]
    fn migrates_v01_database_and_sorts_existing_mail() {
        let dir = std::env::temp_dir().join(format!("mm-mig-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("old.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE messages(id TEXT PRIMARY KEY, account_id TEXT NOT NULL, remote_id TEXT NOT NULL, thread_id TEXT NOT NULL DEFAULT '', message_id_hdr TEXT NOT NULL DEFAULT '', from_name TEXT NOT NULL, from_addr TEXT NOT NULL, to_addrs TEXT NOT NULL DEFAULT '', subject TEXT NOT NULL, snippet TEXT NOT NULL, body TEXT NOT NULL, date INTEGER NOT NULL, unread INTEGER NOT NULL);
              INSERT INTO messages VALUES('a/1','a','1','','','Omar','omar@gmail.com','','hi','yo','yo',10,1);
              INSERT INTO messages VALUES('a/2','a','2','','','GitHub','noreply@github.com','','ci','ok','ok',20,1);").unwrap();
        }
        let db = Db::open(&path).unwrap();
        let imp = db.list_messages(&Filter { view: View::Important, ..Default::default() }, 10).unwrap();
        let oth = db.list_messages(&Filter { view: View::Other, ..Default::default() }, 10).unwrap();
        assert_eq!(imp.len(), 1);
        assert_eq!(imp[0].remote_id, "1");
        assert_eq!(oth[0].remote_id, "2");
        // reopening must not redo or break anything
        drop(db);
        assert!(Db::open(&path).is_ok());
    }
}
