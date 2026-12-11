//! One-time-code detection. Pure functions, no I/O, heavily tested.
//!
//! Strategy: find every digit-ish candidate, score it by how close it sits to
//! "code"-style keywords (English + Arabic), penalise things that look like
//! years / amounts / phone numbers / URLs, and return the best one — but only
//! if the message as a whole actually looks like an OTP mail.

use once_cell::sync::Lazy;
use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Otp {
    pub code: String,
    /// Best-effort sender brand, e.g. "Google" (used to rank suggestions by site).
    pub issuer: String,
}

static CANDIDATE: Lazy<Regex> = Lazy::new(|| {
    // 123456 | 123-456 | 123 456 | 1234 | 12345678 | alnum 6-8 with at least one digit (G-123456 style handled below)
    Regex::new(r"(?x)
        (?P<g>[A-Z]{1,3}-)?                 # optional Google style prefix  G-123456
        (?P<c>\d{3}[\s-]\d{3}               # 123 456 / 123-456
          |\d{4,8}                          # plain 4..8 digits
          |[A-Z0-9]{6,8})                   # alnum (validated later)
    ").unwrap()
});

static KEYWORDS: Lazy<Vec<&'static str>> = Lazy::new(|| {
    vec![
        "code", "otp", "passcode", "one-time", "one time", "verification", "verify",
        "security code", "authentication", "authenticate", "confirm", "pin", "password",
        "sign in", "sign-in", "signin", "log in", "login", "2fa", "two-factor", "2-step",
        // Arabic: code / verification / one-time / password / confirmation
        "رمز", "كود", "التحقق", "كلمة المرور", "تأكيد", "مرة واحدة", "التفعيل",
    ]
});

static NEGATIVE_BEFORE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(aed|usd|eur|sar|\$|€|£|د\.إ|order\s*#?|invoice\s*#?|ref(erence)?\s*#?|tracking\s*#?|tel|phone|call)\W{0,3}$").unwrap()
});
static NEGATIVE_AFTER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\W{0,2}(aed|usd|eur|sar|%|am|pm|min|minutes?|hours?|days?|درهم)").unwrap()
});

/// Map Arabic-Indic / Persian digits to ASCII so "١٢٣٤٥٦" works.
pub fn normalize_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{0660}'..='\u{0669}' => char::from(b'0' + (c as u32 - 0x0660) as u8),
            '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (c as u32 - 0x06F0) as u8),
            _ => c,
        })
        .collect()
}

pub fn guess_issuer(from_name: &str, from_addr: &str) -> String {
    let n = from_name.trim();
    if !n.is_empty() && !n.contains('@') {
        let cleaned = n
            .trim_end_matches(" Team")
            .trim_end_matches(" Support")
            .trim_end_matches(" Security")
            .trim();
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    // fall back to registrable-ish domain label: no-reply@accounts.google.com -> Google
    let domain = from_addr.rsplit('@').next().unwrap_or("");
    let parts: Vec<&str> = domain.split('.').collect();
    let label = if parts.len() >= 2 { parts[parts.len() - 2] } else { domain };
    let mut cs = label.chars();
    match cs.next() {
        Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
        None => String::new(),
    }
}

fn has_keyword(hay_lower: &str) -> bool {
    KEYWORDS.iter().any(|k| hay_lower.contains(k))
}

/// Extract the most likely OTP from a message. Returns None for non-OTP mail.
pub fn extract(subject: &str, body: &str, from_name: &str, from_addr: &str) -> Option<Otp> {
    let subject = normalize_digits(subject);
    // Only the head of the body matters; long newsletters are not OTPs.
    let body: String = normalize_digits(body).chars().take(1500).collect();
    let full = format!("{subject}\n{body}");
    let lower = full.to_lowercase();

    if !has_keyword(&lower) {
        return None;
    }

    let mut best: Option<(i32, String)> = None;

    for (region_bonus, text) in [(3, subject.as_str()), (0, body.as_str())] {
        let text_lower = text.to_lowercase();
        for m in CANDIDATE.captures_iter(text) {
            let whole = m.get(0).unwrap();
            let c = m.name("c").unwrap().as_str();
            let digits: String = c.chars().filter(|ch| ch.is_ascii_digit()).collect();

            // alnum candidates must contain a digit AND a letter (else it's just a number/word)
            let is_alnum = c.chars().any(|ch| ch.is_ascii_uppercase()) && !digits.is_empty();
            if c.chars().all(|ch| ch.is_ascii_uppercase()) {
                continue; // plain word like "PASSWORD"
            }
            if !is_alnum && !(4..=8).contains(&digits.len()) {
                continue;
            }

            let before = &text[..whole.start()];
            let after = &text[whole.end()..];

            // inside URL / email / longer token
            let prev = before.chars().last();
            let next = after.chars().next();
            if matches!(prev, Some('/') | Some('@') | Some('.') | Some('=') | Some('_'))
                && !before.ends_with(". ")
            {
                continue;
            }
            if matches!(next, Some('/') | Some('@') | Some('_')) {
                continue;
            }
            if matches!(next, Some('.')) && after[1..].starts_with(|ch: char| ch.is_ascii_digit()) {
                continue; // decimal number
            }
            if NEGATIVE_BEFORE.is_match(before) || NEGATIVE_AFTER.is_match(after) {
                continue;
            }

            let mut score = 1 + region_bonus;

            // keyword proximity (before is stronger than after)
            let b_tail: String = before.chars().rev().take(70).collect::<Vec<_>>().into_iter().rev().collect();
            let a_head: String = after.chars().take(40).collect();
            let near_before = has_keyword(&b_tail.to_lowercase());
            let near_after = has_keyword(&a_head.to_lowercase());
            if near_before {
                score += 6;
            }
            if near_after {
                score += 3;
            }
            if m.name("g").is_some() {
                score += 4;
            }
            // bare keyword on same line
            let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
            let line_end = after.find('\n').unwrap_or(after.len());
            let line = format!("{}{}", &before[line_start..], &after[..line_end]).to_lowercase();
            if has_keyword(&line) {
                score += 2;
            }

            // 6 digits is by far the most common length
            if digits.len() == 6 {
                score += 2;
            }
            // looks like a year: 19xx/20xx, no strong proximity => reject
            if digits.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")) && !near_before {
                continue;
            }
            // lots of leading zeros / all same digit is suspicious but allowed
            let _ = &text_lower;

            let code = if let Some(g) = m.name("g") {
                format!("{}{}", g.as_str().trim_end_matches('-'), digits)
                    .trim_start_matches(|ch: char| ch.is_ascii_uppercase())
                    .to_string()
            } else if is_alnum {
                c.to_string()
            } else {
                digits.clone()
            };

            // require real proximity unless subject+single candidate
            if score < 5 {
                continue;
            }
            if best.as_ref().map_or(true, |(s, _)| score > *s) {
                best = Some((score, code));
            }
        }
    }

    best.map(|(_, code)| Otp { code, issuer: guess_issuer(from_name, from_addr) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(sub: &str, body: &str) -> Option<String> {
        extract(sub, body, "Acme", "no-reply@acme.com").map(|o| o.code)
    }

    #[test]
    fn plain_six_digit() {
        assert_eq!(ex("Your verification code", "Your code is 482913. It expires in 10 minutes.").as_deref(), Some("482913"));
    }

    #[test]
    fn code_in_subject() {
        assert_eq!(ex("123456 is your Acme verification code", "Hello,").as_deref(), Some("123456"));
    }

    #[test]
    fn google_g_prefix() {
        assert_eq!(ex("Verify", "G-204518 is your Google verification code.").as_deref(), Some("204518"));
    }

    #[test]
    fn spaced_and_dashed() {
        assert_eq!(ex("Security code", "Use 482 913 to sign in").as_deref(), Some("482913"));
        assert_eq!(ex("Security code", "Use 482-913 to sign in").as_deref(), Some("482913"));
    }

    #[test]
    fn arabic_digits_and_keywords() {
        assert_eq!(ex("رمز التحقق", "رمز التحقق الخاص بك هو ٤٨٢٩١٣").as_deref(), Some("482913"));
    }

    #[test]
    fn ignores_years_amounts_orders() {
        assert_eq!(ex("Your receipt", "Order #123456 total AED 4500. Thanks 2025."), None);
        assert_eq!(ex("Newsletter", "Our sale ends in 2025 with 50% off 1000 items"), None);
    }

    #[test]
    fn code_beats_other_numbers() {
        let body = "Your login code is 771903.\nIf you didn't request this, call 8005551234. Order 998877 shipped.";
        assert_eq!(ex("Login", body).as_deref(), Some("771903"));
    }

    #[test]
    fn four_digit_pin() {
        assert_eq!(ex("Your PIN", "Your one-time PIN is 4821").as_deref(), Some("4821"));
    }

    #[test]
    fn year_near_keyword_is_not_rejected_when_it_is_the_code() {
        assert_eq!(ex("Code", "Your verification code: 2031").as_deref(), Some("2031"));
    }

    #[test]
    fn non_otp_mail() {
        assert_eq!(ex("Weekly digest", "Here are 12345 reasons to read more about the 2026 plan"), None);
    }

    #[test]
    fn urls_are_skipped() {
        assert_eq!(ex("Confirm", "Click https://acme.com/verify/123456 to confirm"), None);
    }

    #[test]
    fn alnum_code() {
        assert_eq!(ex("Sign in", "Your sign in code: A7K29Q").as_deref(), Some("A7K29Q"));
    }

    #[test]
    fn issuer_guess() {
        assert_eq!(guess_issuer("", "no-reply@accounts.google.com"), "Google");
        assert_eq!(guess_issuer("GitHub Team", "noreply@github.com"), "GitHub");
    }
}
