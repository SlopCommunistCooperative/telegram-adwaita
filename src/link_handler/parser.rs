use crate::types::ChatId;
use crate::types::UserId;

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// Hosts that serve Telegram web links.
const TELEGRAM_WEB_HOSTS: &[&str] = &["t.me", "telegram.me", "telegram.dog", "telesco.pe"];

/// Schemes that may be handed to the desktop's default URI handler.
const SAFE_EXTERNAL_SCHEMES: &[&str] = &["http", "https", "mailto", "tel", "sms", "ftp", "ftps"];

pub(super) fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let n = prefix.len();
    if s.len() >= n && s.is_char_boundary(n) && s[..n].eq_ignore_ascii_case(prefix) {
        Some(&s[n..])
    } else {
        None
    }
}

/// Returns the part following `tg:` / `tg://` when `url` uses the `tg` scheme.
pub(super) fn strip_tg_scheme(url: &str) -> Option<&str> {
    let rest = strip_prefix_ci(url.trim(), "tg:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

/// Splits an `http(s)://host/...` (or scheme-less `host/...`) URL into its lower-cased host
/// (without `www.`, userinfo and port) and the remaining tail (path, query, fragment).
fn split_web_url(url: &str) -> Option<(String, &str)> {
    let url = url.trim();
    let (explicit, rest) = if let Some(r) = strip_prefix_ci(url, "https://") {
        (true, r)
    } else if let Some(r) = strip_prefix_ci(url, "http://") {
        (true, r)
    } else {
        (false, url)
    };

    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() {
        return None;
    }
    // Scheme-less input must look like a bare host: `mailto:x`, `a@b` etc. are not.
    if !explicit && (authority.contains(':') || authority.contains('@')) {
        return None;
    }

    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or(host_port);
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let host = host.strip_prefix("www.").map(str::to_owned).unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some((host, tail))
    }
}

/// Whether `url` is a Telegram deep link: `tg:`/`tg://...` or a `t.me`-like web link
/// (with or without scheme, `www.` prefix, any letter case).
pub(crate) fn is_telegram_link(url: &str) -> bool {
    let url = url.trim();
    if strip_tg_scheme(url).is_some() {
        return true;
    }
    split_web_url(url)
        .map(|(host, _)| TELEGRAM_WEB_HOSTS.contains(&host.as_str()))
        .unwrap_or(false)
}

/// Makes sure a Telegram link carries a scheme TDLib accepts.
pub(crate) fn normalize_telegram_url(url: &str) -> String {
    let url = url.trim();
    if strip_tg_scheme(url).is_some()
        || strip_prefix_ci(url, "https://").is_some()
        || strip_prefix_ci(url, "http://").is_some()
    {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

/// Returns the URI scheme of `url`, if it has one (`host:port` is not a scheme).
fn url_scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }

    let lower = scheme.to_ascii_lowercase();
    if lower == "tg" || SAFE_EXTERNAL_SCHEMES.contains(&lower.as_str()) {
        return Some(scheme);
    }

    // `localhost:8080/path` is a host and a port, not a scheme.
    let after = &url[colon + 1..];
    let digits = after.chars().take_while(char::is_ascii_digit).count();
    if digits > 0
        && after[digits..]
            .chars()
            .next()
            .map_or(true, |c| matches!(c, '/' | '?' | '#'))
    {
        return None;
    }
    Some(scheme)
}

/// Validates / normalizes a non-Telegram URL before it is passed to the desktop.
/// Returns `None` for empty URLs and for schemes that must never be launched
/// (`file:`, `javascript:`, `tg:` loops, ...).
pub(crate) fn sanitize_external_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(|c| c.is_control()) {
        return None;
    }
    match url_scheme(url) {
        Some(scheme) => {
            let lower = scheme.to_ascii_lowercase();
            SAFE_EXTERNAL_SCHEMES
                .contains(&lower.as_str())
                .then(|| url.to_owned())
        }
        None => Some(format!("https://{url}")),
    }
}

/// Decodes `%XX` escapes (invalid escapes are kept verbatim).
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits `tg://path?query` into the lower-cased path and the raw query string.
fn split_tg_link(url: &str) -> Option<(String, &str)> {
    let rest = strip_tg_scheme(url)?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some((path.trim_matches('/').to_ascii_lowercase(), query))
}

/// Looks up `key` in a raw query string. The fragment is intentionally *not* split off:
/// `tg://search?query=#news` carries the `#` as part of the value.
fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// Links generated locally by `utils::parse_formatted_text` that TDLib does not know about,
/// plus the `tg://user?id=` / `tg://openmessage` forms used for mentions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocalLink {
    /// `tg://user?id=123` — text mention (`MentionName`).
    User(UserId),
    /// `tg://openmessage?user_id=..|chat_id=..[&message_id=..]`.
    OpenMessage {
        user_id: Option<UserId>,
        chat_id: Option<ChatId>,
        message_id: Option<i64>,
    },
    /// `tg://bot_command?command=/start@bot` — clickable `/command`.
    BotCommand(String),
    /// `tg://search?query=#hashtag` — hashtag / cashtag.
    Search(String),
    /// `tg://bank_card?number=...`.
    BankCard(String),
    /// `tg://timestamp?t=90` — media timestamp (seconds).
    Timestamp(i32),
}

/// Parses the application-internal `tg://` forms. Returns `None` for everything TDLib
/// should resolve itself (`tg://resolve`, `tg://join`, ...).
pub(crate) fn parse_local_link(url: &str) -> Option<LocalLink> {
    let (path, query) = split_tg_link(url)?;
    match path.as_str() {
        "user" => query_param(query, "id")?
            .trim()
            .parse::<UserId>()
            .ok()
            .filter(|id| *id > 0)
            .map(LocalLink::User),
        "openmessage" => {
            let parse = |key: &str| query_param(query, key).and_then(|v| v.trim().parse().ok());
            let user_id: Option<UserId> = parse("user_id").filter(|id| *id > 0);
            let chat_id: Option<ChatId> = parse("chat_id").filter(|id| *id != 0);
            let message_id: Option<i64> = parse("message_id").filter(|id| *id > 0);
            if user_id.is_none() && chat_id.is_none() {
                None
            } else {
                Some(LocalLink::OpenMessage {
                    user_id,
                    chat_id,
                    message_id,
                })
            }
        }
        "bot_command" => query_param(query, "command")
            .map(|c| c.trim().to_owned())
            .filter(|c| c.len() > 1 && c.starts_with('/') && !c.contains(char::is_whitespace))
            .map(LocalLink::BotCommand),
        "search" => query_param(query, "query")
            .filter(|q| !q.trim().is_empty())
            .map(LocalLink::Search),
        "bank_card" => query_param(query, "number")
            .filter(|n| !n.trim().is_empty())
            .map(LocalLink::BankCard),
        "timestamp" => query_param(query, "t")?
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|t| *t >= 0)
            .map(LocalLink::Timestamp),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tg_scheme_links() {
        assert!(is_telegram_link("tg://resolve?domain=durov"));
        assert!(is_telegram_link("TG://resolve?domain=durov"));
        assert!(is_telegram_link("tg:resolve?domain=durov"));
        assert!(is_telegram_link("  tg://join?invite=abc  "));
        assert!(is_telegram_link("tg://user?id=123"));
        assert!(!is_telegram_link("tg://"));
        assert!(!is_telegram_link("tg:"));
        assert!(!is_telegram_link("tgx://resolve"));
    }

    #[test]
    fn detects_web_links() {
        assert!(is_telegram_link("https://t.me/durov"));
        assert!(is_telegram_link("http://telegram.me/durov"));
        assert!(is_telegram_link("https://telegram.dog/durov"));
        assert!(is_telegram_link("t.me/s/chan/123"));
        assert!(is_telegram_link("t.me/+AbCdEf"));
        assert!(is_telegram_link("telegram.me/addstickers/Cats"));
        assert!(is_telegram_link("https://www.t.me/durov"));
        assert!(is_telegram_link("HTTPS://T.ME/Durov"));
        assert!(is_telegram_link("https://t.me:443/durov?start=1#x"));
        assert!(is_telegram_link("https://telesco.pe/channel/5"));
        assert!(is_telegram_link("\t https://t.me/durov \n"));
    }

    #[test]
    fn rejects_non_telegram_links() {
        assert!(!is_telegram_link("https://example.com"));
        assert!(!is_telegram_link("https://example.com/t.me/durov"));
        assert!(!is_telegram_link("https://example.com/?u=https://t.me/x"));
        assert!(!is_telegram_link("https://t.me.evil.com/durov"));
        assert!(!is_telegram_link("https://evil-t.me/durov"));
        assert!(!is_telegram_link("https://t.me@evil.com/durov"));
        assert!(!is_telegram_link("mailto:someone@t.me"));
        assert!(!is_telegram_link("someone@t.me"));
        assert!(!is_telegram_link("tel:+123456"));
        assert!(!is_telegram_link("file:///etc/passwd"));
        assert!(!is_telegram_link("ftp://t.me/file"));
        assert!(!is_telegram_link(""));
        assert!(!is_telegram_link("   "));
    }

    #[test]
    fn userinfo_pointing_at_telegram_is_still_telegram() {
        // The *host* is t.me, `evil.com` is only the user name.
        assert!(is_telegram_link("https://evil.com@t.me/durov"));
    }

    #[test]
    fn normalizes_telegram_urls() {
        assert_eq!(normalize_telegram_url("t.me/durov"), "https://t.me/durov");
        assert_eq!(
            normalize_telegram_url(" https://t.me/durov "),
            "https://t.me/durov"
        );
        assert_eq!(
            normalize_telegram_url("tg://resolve?domain=x"),
            "tg://resolve?domain=x"
        );
        assert_eq!(normalize_telegram_url("http://t.me/x"), "http://t.me/x");
    }

    #[test]
    fn sanitizes_external_urls() {
        assert_eq!(
            sanitize_external_url("https://example.com/a?b=c"),
            Some("https://example.com/a?b=c".into())
        );
        assert_eq!(
            sanitize_external_url("  http://example.com  "),
            Some("http://example.com".into())
        );
        assert_eq!(
            sanitize_external_url("example.com/path"),
            Some("https://example.com/path".into())
        );
        assert_eq!(
            sanitize_external_url("localhost:8080/x"),
            Some("https://localhost:8080/x".into())
        );
        assert_eq!(
            sanitize_external_url("mailto:a@b.c"),
            Some("mailto:a@b.c".into())
        );
        assert_eq!(sanitize_external_url("tel:+123"), Some("tel:+123".into()));
        assert_eq!(sanitize_external_url("file:///etc/passwd"), None);
        assert_eq!(sanitize_external_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_external_url("tg://resolve?domain=x"), None);
        assert_eq!(sanitize_external_url(""), None);
        assert_eq!(sanitize_external_url("https://a.b/\nx"), None);
    }

    #[test]
    fn parses_user_mentions() {
        assert_eq!(
            parse_local_link("tg://user?id=123"),
            Some(LocalLink::User(123))
        );
        assert_eq!(parse_local_link("tg:user?id=42"), Some(LocalLink::User(42)));
        assert_eq!(parse_local_link("tg://user?id=abc"), None);
        assert_eq!(parse_local_link("tg://user?id=0"), None);
        assert_eq!(parse_local_link("tg://user?id=-5"), None);
        assert_eq!(parse_local_link("tg://user"), None);
    }

    #[test]
    fn parses_bot_commands() {
        assert_eq!(
            parse_local_link("tg://bot_command?command=/start"),
            Some(LocalLink::BotCommand("/start".into()))
        );
        assert_eq!(
            parse_local_link("tg://bot_command?command=/start@my_bot"),
            Some(LocalLink::BotCommand("/start@my_bot".into()))
        );
        assert_eq!(
            parse_local_link("tg://bot_command?command=%2Fhelp"),
            Some(LocalLink::BotCommand("/help".into()))
        );
        assert_eq!(parse_local_link("tg://bot_command?command=start"), None);
        assert_eq!(parse_local_link("tg://bot_command?command=/"), None);
        assert_eq!(parse_local_link("tg://bot_command"), None);
    }

    #[test]
    fn parses_search_bank_card_and_timestamp() {
        assert_eq!(
            parse_local_link("tg://search?query=#news"),
            Some(LocalLink::Search("#news".into()))
        );
        assert_eq!(
            parse_local_link("tg://search?query=$TON"),
            Some(LocalLink::Search("$TON".into()))
        );
        assert_eq!(parse_local_link("tg://search?query="), None);
        assert_eq!(
            parse_local_link("tg://bank_card?number=4111111111111111"),
            Some(LocalLink::BankCard("4111111111111111".into()))
        );
        assert_eq!(
            parse_local_link("tg://timestamp?t=90"),
            Some(LocalLink::Timestamp(90))
        );
        assert_eq!(parse_local_link("tg://timestamp?t=-1"), None);
    }

    #[test]
    fn parses_openmessage() {
        assert_eq!(
            parse_local_link("tg://openmessage?user_id=7&message_id=9"),
            Some(LocalLink::OpenMessage {
                user_id: Some(7),
                chat_id: None,
                message_id: Some(9)
            })
        );
        assert_eq!(
            parse_local_link("tg://openmessage?chat_id=-100123"),
            Some(LocalLink::OpenMessage {
                user_id: None,
                chat_id: Some(-100123),
                message_id: None
            })
        );
        assert_eq!(parse_local_link("tg://openmessage?message_id=9"), None);
    }

    #[test]
    fn leaves_tdlib_links_to_tdlib() {
        assert_eq!(parse_local_link("tg://resolve?domain=durov"), None);
        assert_eq!(parse_local_link("tg://join?invite=abc"), None);
        assert_eq!(parse_local_link("tg://msg?text=hi"), None);
        assert_eq!(parse_local_link("https://t.me/durov"), None);
        assert_eq!(parse_local_link("https://example.com"), None);
    }

    #[test]
    fn percent_decoding_is_lenient() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%2Fstart"), "/start");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%4"), "%4");
        assert_eq!(percent_decode("%d0%9f"), "П");
    }

    #[test]
    fn links_generated_by_utils_round_trip() {
        // These hrefs are produced by `utils::parse_formatted_text`.
        for (href, expected) in [
            ("tg://user?id=42", LocalLink::User(42)),
            (
                "tg://bot_command?command=/start",
                LocalLink::BotCommand("/start".into()),
            ),
            ("tg://search?query=#news", LocalLink::Search("#news".into())),
            (
                "tg://bank_card?number=4111",
                LocalLink::BankCard("4111".into()),
            ),
            ("tg://timestamp?t=12", LocalLink::Timestamp(12)),
        ] {
            assert_eq!(parse_local_link(href), Some(expected), "{href}");
            assert!(is_telegram_link(href));
        }
        // Mentions are resolved by TDLib.
        assert!(is_telegram_link("tg://resolve?domain=alice"));
        assert_eq!(parse_local_link("tg://resolve?domain=alice"), None);
    }
}
