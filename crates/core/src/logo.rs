//! Who is this sender? A known company (logo), some other automated sender, or a real person.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brand {
    pub name: &'static str,
    /// 0xRRGGBB brand colour, used for the fallback badge.
    pub color: u32,
    pub glyph: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sender {
    /// A company we recognise.
    Brand(Brand, String),
    /// Automated sender we don't recognise (domain kept for a favicon lookup).
    Bot(String),
    /// A real person.
    Human,
}

const BRANDS: &[(&str, Brand)] = &[
    ("google.com", Brand { name: "Google", color: 0x4285F4, glyph: "G" }),
    ("gmail.com", Brand { name: "Gmail", color: 0xEA4335, glyph: "M" }),
    ("youtube.com", Brand { name: "YouTube", color: 0xFF0000, glyph: "Y" }),
    ("github.com", Brand { name: "GitHub", color: 0x24292F, glyph: "GH" }),
    ("microsoft.com", Brand { name: "Microsoft", color: 0x00A4EF, glyph: "M" }),
    ("microsoftonline.com", Brand { name: "Microsoft", color: 0x00A4EF, glyph: "M" }),
    ("office.com", Brand { name: "Microsoft", color: 0xD83B01, glyph: "O" }),
    ("live.com", Brand { name: "Microsoft", color: 0x00A4EF, glyph: "M" }),
    ("apple.com", Brand { name: "Apple", color: 0x111111, glyph: "A" }),
    ("icloud.com", Brand { name: "iCloud", color: 0x3693F3, glyph: "i" }),
    ("amazon.com", Brand { name: "Amazon", color: 0xFF9900, glyph: "a" }),
    ("amazon.ae", Brand { name: "Amazon", color: 0xFF9900, glyph: "a" }),
    ("noon.com", Brand { name: "noon", color: 0xFEEE00, glyph: "n" }),
    ("meta.com", Brand { name: "Meta", color: 0x0866FF, glyph: "M" }),
    ("facebook.com", Brand { name: "Facebook", color: 0x1877F2, glyph: "f" }),
    ("facebookmail.com", Brand { name: "Facebook", color: 0x1877F2, glyph: "f" }),
    ("instagram.com", Brand { name: "Instagram", color: 0xE1306C, glyph: "IG" }),
    ("whatsapp.com", Brand { name: "WhatsApp", color: 0x25D366, glyph: "W" }),
    ("x.com", Brand { name: "X", color: 0x000000, glyph: "X" }),
    ("twitter.com", Brand { name: "X", color: 0x000000, glyph: "X" }),
    ("linkedin.com", Brand { name: "LinkedIn", color: 0x0A66C2, glyph: "in" }),
    ("discord.com", Brand { name: "Discord", color: 0x5865F2, glyph: "D" }),
    ("discordapp.com", Brand { name: "Discord", color: 0x5865F2, glyph: "D" }),
    ("roblox.com", Brand { name: "Roblox", color: 0xE2231A, glyph: "R" }),
    ("steampowered.com", Brand { name: "Steam", color: 0x1B2838, glyph: "S" }),
    ("epicgames.com", Brand { name: "Epic Games", color: 0x2A2A2A, glyph: "E" }),
    ("riotgames.com", Brand { name: "Riot Games", color: 0xD13639, glyph: "R" }),
    ("spotify.com", Brand { name: "Spotify", color: 0x1DB954, glyph: "S" }),
    ("netflix.com", Brand { name: "Netflix", color: 0xE50914, glyph: "N" }),
    ("openai.com", Brand { name: "OpenAI", color: 0x10A37F, glyph: "O" }),
    ("anthropic.com", Brand { name: "Anthropic", color: 0xD97757, glyph: "A" }),
    ("cloudflare.com", Brand { name: "Cloudflare", color: 0xF38020, glyph: "CF" }),
    ("stripe.com", Brand { name: "Stripe", color: 0x635BFF, glyph: "S" }),
    ("paypal.com", Brand { name: "PayPal", color: 0x003087, glyph: "P" }),
    ("uber.com", Brand { name: "Uber", color: 0x000000, glyph: "U" }),
    ("careem.com", Brand { name: "Careem", color: 0x00B140, glyph: "C" }),
    ("talabat.com", Brand { name: "talabat", color: 0xFF5A00, glyph: "t" }),
    ("emirates.com", Brand { name: "Emirates", color: 0xD71921, glyph: "E" }),
    ("etihad.com", Brand { name: "Etihad", color: 0xBD8B13, glyph: "E" }),
    ("adu.ac.ae", Brand { name: "Abu Dhabi University", color: 0x8B1A2B, glyph: "AD" }),
    ("cbuae.gov.ae", Brand { name: "CBUAE", color: 0x1F5F3A, glyph: "CB" }),
    ("superhuman.com", Brand { name: "Superhuman", color: 0x7B61FF, glyph: "S" }),
    ("notion.so", Brand { name: "Notion", color: 0x111111, glyph: "N" }),
    ("slack.com", Brand { name: "Slack", color: 0x4A154B, glyph: "S" }),
    ("zoom.us", Brand { name: "Zoom", color: 0x0B5CFF, glyph: "Z" }),
    ("figma.com", Brand { name: "Figma", color: 0xF24E1E, glyph: "F" }),
    ("dropbox.com", Brand { name: "Dropbox", color: 0x0061FF, glyph: "D" }),
    ("adobe.com", Brand { name: "Adobe", color: 0xFA0F00, glyph: "A" }),
    ("namecheap.com", Brand { name: "Namecheap", color: 0xDE3723, glyph: "N" }),
    ("vercel.com", Brand { name: "Vercel", color: 0x000000, glyph: "V" }),
    ("snapchat.com", Brand { name: "Snapchat", color: 0xFFFC00, glyph: "S" }),
    ("patreon.com", Brand { name: "Patreon", color: 0x000000, glyph: "P" }),
    ("tiktok.com", Brand { name: "TikTok", color: 0x000000, glyph: "T" }),
    ("twitch.tv", Brand { name: "Twitch", color: 0x9146FF, glyph: "T" }),
    ("reddit.com", Brand { name: "Reddit", color: 0xFF4500, glyph: "r" }),
    ("redditmail.com", Brand { name: "Reddit", color: 0xFF4500, glyph: "r" }),
    ("telegram.org", Brand { name: "Telegram", color: 0x26A5E4, glyph: "T" }),
    ("airbnb.com", Brand { name: "Airbnb", color: 0xFF5A5F, glyph: "A" }),
    ("booking.com", Brand { name: "Booking.com", color: 0x003A9A, glyph: "B" }),
    ("nvidia.com", Brand { name: "NVIDIA", color: 0x76B900, glyph: "N" }),
    ("samsung.com", Brand { name: "Samsung", color: 0x1428A0, glyph: "S" }),
    ("ebay.com", Brand { name: "eBay", color: 0xE53238, glyph: "e" }),
    ("aliexpress.com", Brand { name: "AliExpress", color: 0xFF4747, glyph: "A" }),
    ("binance.com", Brand { name: "Binance", color: 0xF0B90B, glyph: "B" }),
    ("coinbase.com", Brand { name: "Coinbase", color: 0x0052FF, glyph: "C" }),
    ("revolut.com", Brand { name: "Revolut", color: 0x191C1F, glyph: "R" }),
    ("klarna.com", Brand { name: "Klarna", color: 0xFFB3C7, glyph: "K" }),
    ("ko-fi.com", Brand { name: "Ko-fi", color: 0xFF6433, glyph: "K" }),
    ("duolingo.com", Brand { name: "Duolingo", color: 0x58CC02, glyph: "D" }),
    ("pinterest.com", Brand { name: "Pinterest", color: 0xBD081C, glyph: "P" }),
    ("playstation.com", Brand { name: "PlayStation", color: 0x0070D1, glyph: "PS" }),
    ("wise.com", Brand { name: "Wise", color: 0x9FE870, glyph: "W" }),
    ("threads.net", Brand { name: "Threads", color: 0x000000, glyph: "@" }),
    ("perplexity.ai", Brand { name: "Perplexity", color: 0x1FB8CD, glyph: "P" }),
    ("claude.ai", Brand { name: "Claude", color: 0xD97757, glyph: "C" }),
    ("claude.com", Brand { name: "Claude", color: 0xD97757, glyph: "C" }),
];

/// "billing@mail.cloudflare.com" -> "cloudflare.com"; "x@cbuae.gov.ae" -> "cbuae.gov.ae".
pub fn root_domain(addr: &str) -> String {
    let host = addr.rsplit('@').next().unwrap_or("").trim().trim_end_matches('>').to_lowercase();
    let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return host;
    }
    let n = parts.len();
    let second_level = matches!(parts[n - 2], "co" | "com" | "gov" | "org" | "net" | "ac" | "edu");
    let keep = if second_level { 3 } else { 2 };
    parts[n.saturating_sub(keep)..].join(".")
}

pub fn brand_for_domain(domain: &str) -> Option<Brand> {
    BRANDS.iter().find(|(d, _)| *d == domain).map(|(_, b)| *b)
}

/// Free-mail providers are people, not companies.
const PERSONAL_DOMAINS: &[&str] = &["gmail.com", "outlook.com", "hotmail.com", "live.com", "yahoo.com", "icloud.com", "proton.me", "protonmail.com", "me.com", "msn.com"];

/// gmail.com / outlook.com style addresses.
pub fn is_personal_domain(addr: &str) -> bool {
    PERSONAL_DOMAINS.contains(&root_domain(addr).as_str())
}

const BOT_WORDS: &[&str] = &[
    "noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "notification", "notify", "info", "support", "hello", "team", "news",
    "alert", "account", "billing", "security", "service", "mailer", "update", "statement", "marketing", "admin", "contact", "help",
    "verify", "auth", "welcome", "digest", "receipt", "order", "payment", "card", "bounce", "reply", "promo", "offers", "community",
];

/// A real person writing from a company address: "Haroon Tariq" <haroon.tariq@corp.ae>.
/// The address has to share a piece of the display name; "Snapchat" <no-reply@snapchat.com> doesn't.
pub fn looks_human(name: &str, addr: &str) -> bool {
    let local = addr.split('@').next().unwrap_or("").to_lowercase();
    if BOT_WORDS.iter().any(|w| local.contains(w)) {
        return false;
    }
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.to_lowercase())
        .collect();
    if words.len() < 2 {
        return false;
    }
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    words.iter().any(|w| w.chars().count() >= 3 && local.contains(w.as_str())) || (initials.len() >= 2 && local.starts_with(&initials))
}

pub fn classify(name: &str, from_addr: &str, bulk: bool) -> Sender {
    let domain = root_domain(from_addr);
    let personal = PERSONAL_DOMAINS.contains(&domain.as_str());
    if !personal || bulk {
        if let Some(b) = brand_for_domain(&domain) {
            return Sender::Brand(b, domain);
        }
    }
    if personal && !bulk {
        return Sender::Human;
    }
    // a real name on a matching company address is a person even if their mail looks bulk-ish
    if !personal && looks_human(name, from_addr) {
        return Sender::Human;
    }
    Sender::Bot(domain)
}

pub fn logo_path(domain: &str) -> PathBuf {
    crate::paths::data_dir().join("logos").join(format!("{domain}.png"))
}

/// A downloaded logo, if we have one.
pub fn cached(domain: &str) -> Option<PathBuf> {
    // bundled flat mark first: crisp, offline, no background tile
    if let Some(slug) = crate::brand_icons::slug_for(domain) {
        let p = crate::paths::data_dir().join("logos").join(format!("{slug}.svg"));
        if !p.is_file() {
            let _ = std::fs::create_dir_all(p.parent()?);
            std::fs::write(&p, crate::brand_icons::svg(slug)?).ok()?;
        }
        return Some(p);
    }
    let p = logo_path(domain);
    p.is_file().then_some(p)
}

/// Marker so a domain with no favicon isn't asked for again every refresh.
pub fn known_missing(domain: &str) -> bool {
    crate::paths::data_dir().join("logos").join(format!("{domain}.none")).is_file()
}

/// Download the site's icon once and keep it on disk.
pub async fn fetch(domain: &str) -> bool {
    let dir = crate::paths::data_dir().join("logos");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let url = format!("https://www.google.com/s2/favicons?domain={domain}&sz=64");
    let ok = async {
        let r = reqwest::get(&url).await.ok()?;
        if !r.status().is_success() {
            return None;
        }
        let bytes = r.bytes().await.ok()?;
        // 16px grey globe placeholders are tiny; real logos are bigger
        (bytes.len() > 400).then_some(bytes)
    }
    .await;
    match ok {
        Some(b) => std::fs::write(logo_path(domain), &b).is_ok(),
        None => {
            let _ = std::fs::write(dir.join(format!("{domain}.none")), b"");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert_eq!(root_domain("billing@mail.cloudflare.com"), "cloudflare.com");
        assert_eq!(root_domain("a@cbuae.gov.ae"), "cbuae.gov.ae");
        assert_eq!(root_domain("a@x.y.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(root_domain("omar@gmail.com"), "gmail.com");
    }

    #[test]
    fn people_vs_companies() {
        assert_eq!(classify("Omar", "omar@gmail.com", false), Sender::Human);
        assert!(matches!(classify("GitHub", "noreply@github.com", true), Sender::Brand(b, _) if b.name == "GitHub"));
        assert!(matches!(classify("Google", "no-reply@accounts.google.com", true), Sender::Brand(b, _) if b.name == "Google"));
        assert!(matches!(classify("Shop", "deals@randomshop.io", true), Sender::Bot(_)));
        // a colleague at a company is still a person
        assert_eq!(classify("Blessie Cruz", "blessie@somecorp.ae", false), Sender::Human);
        assert!(matches!(classify("Snapchat", "no-reply@accounts.snapchat.com", false), Sender::Brand(b, _) if b.name == "Snapchat"));
        assert!(matches!(classify("Wio", "hello@wio.io", false), Sender::Bot(_)));
        assert!(matches!(classify("CCLC_CARDSFE", "cclc_cardsfe@adcb.com", false), Sender::Bot(_)));
        assert_eq!(classify("Haroon Tariq", "haroon.tariq@corp.ae", false), Sender::Human);
        // a person at a known brand (not bulk): show the logo, it's their company
        assert!(matches!(classify("Jane", "jane@stripe.com", false), Sender::Brand(..)));
    }
}
