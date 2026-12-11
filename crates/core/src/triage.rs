//! Split-inbox classifier: is this mail from a *person* (Important) or is it bulk/automated (Other)?
//! Cheap heuristics on the sender, list headers and body. Runs once at ingest, stored in the DB.

use once_cell::sync::Lazy;
use regex::Regex;

static BULK_LOCAL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(no[-_.]?reply|do[-_.]?not[-_.]?reply|donotreply|noreply|notifications?|notify|newsletter|news|marketing|mailer|mailer-daemon|updates?|alerts?|digest|offers?|promo(tions?)?|deals|hello|hi|team|info|support|help|billing|receipts?|invoices?|orders?|shipping|security|account|accounts|admin|bounce[s]?|automated|system|service|community|events?|welcome)([-_.+0-9].*)?$",
    )
    .unwrap()
});

static BULK_DOMAIN_PART: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|\.)(mail|email|e|em|news|newsletter|mg|bounce|bounces|notify|notifications|send|sendgrid|mailchimp|mcsv|rsgsv|amazonses|mailgun|constantcontact|campaign-archive|substack|beehiiv)\.").unwrap()
});

static BULK_BODY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(unsubscribe|manage (your )?(email )?preferences|view (this email )?in (your )?browser|you('| a)re receiving this (email|message) because|to stop receiving)").unwrap());

/// `list_unsubscribe`: true when the raw message carried a `List-Unsubscribe` header (strongest signal).
pub fn is_bulk(from_addr: &str, from_name: &str, body: &str, list_unsubscribe: bool) -> bool {
    if list_unsubscribe {
        return true;
    }
    let addr = from_addr.to_lowercase();
    let (local, domain) = addr.split_once('@').unwrap_or((addr.as_str(), ""));
    if BULK_LOCAL.is_match(local) {
        return true;
    }
    if BULK_DOMAIN_PART.is_match(&format!("{domain}.")) {
        return true;
    }
    // a human sender usually has a personal-looking display name; brands often use their own name
    let _ = from_name;
    // only scan the tail+head of the body; footers carry the unsubscribe link
    let head: String = body.chars().take(4000).collect();
    let tail: String = body.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect();
    BULK_BODY.is_match(&head) || BULK_BODY.is_match(&tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_important() {
        assert!(!is_bulk("omar.alali@gmail.com", "Omar", "yo are you coming tonight?", false));
        assert!(!is_bulk("hazza@outlook.com", "Hazza", "check this CV", false));
        assert!(!is_bulk("blessie.hr@cbuae.gov.ae", "Blessie", "Please confirm your start date.", false));
    }

    #[test]
    fn automated_are_other() {
        assert!(is_bulk("noreply@github.com", "GitHub", "x", false));
        assert!(is_bulk("no-reply@accounts.google.com", "Google", "x", false));
        assert!(is_bulk("notifications@vercel.com", "Vercel", "x", false));
        assert!(is_bulk("billing@cloudflare.com", "Cloudflare", "x", false));
        assert!(is_bulk("someone@mail.substack.com", "Writer", "x", false));
        assert!(is_bulk("a@b.com", "A", "x", true));
    }

    #[test]
    fn unsubscribe_footer_is_other() {
        let body = format!("{}\n\nYou are receiving this email because you signed up. Unsubscribe here.", "hello ".repeat(200));
        assert!(is_bulk("jane@brand.com", "Jane", &body, false));
    }
}
