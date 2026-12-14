//! The little pills on each row (receipt, newsletter, work…). Computed from the message, nothing stored.

use crate::logo::{self, Sender};
use crate::model::Message;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Label {
    pub name: &'static str,
    /// hue 0..1 for the pill colour
    pub hue: f32,
    /// what the pill means, for its tooltip
    pub tip: &'static str,
}

const RECEIPT: Label = Label { name: "receipt", hue: 0.40, tip: "Receipt, invoice or order" };
const NEWSLETTER: Label = Label { name: "newsletter", hue: 0.08, tip: "Bulk mail with an unsubscribe link" };
const SECURITY: Label = Label { name: "security", hue: 0.0, tip: "Sign-in, verification or security alert" };
const TRAVEL: Label = Label { name: "travel", hue: 0.55, tip: "Flights, bookings, itineraries" };
const EVENT: Label = Label { name: "event", hue: 0.75, tip: "Calendar invitation" };
const WORK: Label = Label { name: "work", hue: 0.62, tip: "A person at a company" };
const SOCIAL: Label = Label { name: "social", hue: 0.88, tip: "Social network or community" };

/// Whole-word-ish match: "boarding" must not fire on "onboarding".
fn has(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| {
        s.match_indices(w).any(|(i, _)| {
            let before = s[..i].chars().next_back();
            let after = s[i + w.len()..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric()) && !after.is_some_and(|c| c.is_alphanumeric())
        })
    })
}

const SOCIAL_BRANDS: &[&str] = &["LinkedIn", "Facebook", "Instagram", "Discord", "X", "WhatsApp", "Roblox", "YouTube"];

/// At most two labels, most specific first.
pub fn labels(m: &Message) -> Vec<Label> {
    let subj = m.subject.to_lowercase();
    let mut out: Vec<Label> = vec![];
    if m.extra.invite.is_some() || has(&subj, &["invitation:", "invited you", "accepted:", "declined:", "updated invitation"]) {
        out.push(EVENT);
    }
    if has(&subj, &["verification code", "security alert", "new login", "sign-in", "sign in", "password", "one-time", "is your code", "رمز"]) {
        out.push(SECURITY);
    }
    if has(&subj, &["receipt", "invoice", "your order", "order confirmation", "payment", "has shipped", "refund", "subscription", "billing"]) {
        out.push(RECEIPT);
    }
    if has(&subj, &["flight", "booking", "itinerary", "boarding", "reservation", "check-in"]) {
        out.push(TRAVEL);
    }
    match logo::classify(&m.from_name, &m.from_addr, m.bulk) {
        Sender::Brand(b, _) if SOCIAL_BRANDS.contains(&b.name) && out.is_empty() => out.push(SOCIAL),
        Sender::Human if !logo::is_personal_domain(&m.from_addr) => out.push(WORK),
        _ => {}
    }
    if m.bulk && !m.extra.unsub.is_empty() && out.is_empty() {
        out.push(NEWSLETTER);
    }
    out.truncate(2);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(from: &str, subject: &str, bulk: bool) -> Message {
        Message { from_addr: from.into(), subject: subject.into(), bulk, ..Default::default() }
    }

    #[test]
    fn pills() {
        assert_eq!(labels(&msg("billing@cloudflare.com", "Your invoice is ready", true))[0].name, "receipt");
        let mut b = msg("blessie@somecorp.ae", "Please confirm your start date", false);
        b.from_name = "Blessie Cruz".into();
        assert_eq!(labels(&b)[0].name, "work");
        assert!(labels(&msg("no-reply@accounts.snapchat.com", "Snapchat Login Verification Code", false)).iter().all(|l| l.name != "work"));
        assert!(labels(&msg("omar@gmail.com", "yo", false)).is_empty());
        assert!(labels(&msg("omar@gmail.com", "Welcome aboard: your onboarding", false)).iter().all(|l| l.name != "travel"));
        let mut n = msg("news@theverge.com", "Today's top stories", true);
        n.extra.unsub = "<https://x>".into();
        assert_eq!(labels(&n)[0].name, "newsletter");
        assert_eq!(labels(&msg("no-reply@accounts.google.com", "G-482913 is your Google verification code", true))[0].name, "security");
    }
}
