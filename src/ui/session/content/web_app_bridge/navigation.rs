use std::path::Path;
use std::path::PathBuf;

/// Extracts the lowercase host of an absolute `http(s)` URL.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        host_port.split(':').next()?
    };

    if host.is_empty() {
        None
    } else {
        Some(host.to_owned())
    }
}

pub(crate) fn is_http_url(url: &str) -> bool {
    url_host(url).is_some()
}

/// `t.me` and its aliases (and their subdomains).
pub(crate) fn is_telegram_link(url: &str) -> bool {
    match url_host(url) {
        Some(host) => ["t.me", "telegram.me", "telegram.dog"]
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}"))),
        None => false,
    }
}

/// Builds the `https://t.me/…` link for `web_app_open_tg_link`'s `path_full`.
pub(crate) fn tg_link_from_path(path_full: &str) -> Option<String> {
    let path = path_full.trim();
    if !path.starts_with('/') || path.starts_with("//") || path.chars().any(char::is_control) {
        return None;
    }
    Some(format!("https://t.me{path}"))
}

/// Reduces a Mini App supplied file name to a harmless single path component.
pub(crate) fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();

    if cleaned.is_empty() {
        "file".to_owned()
    } else {
        cleaned.chars().take(200).collect()
    }
}

/// What to do with a navigation requested by the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NavigationDecision {
    /// Let WebKit proceed.
    Allow,
    /// Cancel and open the link inside the application.
    OpenTelegram(String),
    /// Cancel and open the link in the system browser.
    OpenExternal(String),
    /// Cancel silently.
    Block,
}

/// Decides how to treat a navigation to `uri`. `new_window` is `true` for `window.open` /
/// `target=_blank` style navigations.
pub(crate) fn classify_navigation(uri: &str, new_window: bool) -> NavigationDecision {
    let lower = uri.trim().to_ascii_lowercase();

    if lower.starts_with("tg:") || is_telegram_link(uri) {
        return NavigationDecision::OpenTelegram(uri.trim().to_owned());
    }

    if is_http_url(uri) {
        return if new_window {
            NavigationDecision::OpenExternal(uri.trim().to_owned())
        } else {
            NavigationDecision::Allow
        };
    }

    if !new_window && (lower.starts_with("about:") || lower.starts_with("blob:")) {
        return NavigationDecision::Allow;
    }

    NavigationDecision::Block
}

/// Escapes `_` so that Adwaita does not treat it as a mnemonic marker in response labels.
pub(crate) fn escape_mnemonic(label: &str) -> String {
    label.replace('_', "__")
}

/// Returns `dir/name`, or `dir/name (1).ext`, `dir/name (2).ext`, … if that already exists.
pub(crate) fn unique_file_path(dir: &Path, file_name: &str) -> PathBuf {
    let name = sanitize_file_name(file_name);
    let candidate = dir.join(&name);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(&name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str());

    for i in 1..10_000 {
        let numbered = match ext {
            Some(ext) => format!("{stem} ({i}).{ext}"),
            None => format!("{stem} ({i})"),
        };
        let candidate = dir.join(numbered);
        if !candidate.exists() {
            return candidate;
        }
    }

    candidate
}


#[cfg(test)]
mod tests {
    use super::*;

    // URLs & files

    #[test]
    fn url_helpers() {
        assert_eq!(url_host("https://Example.com:8080/a?b#c").as_deref(), Some("example.com"));
        assert_eq!(url_host("http://user:pw@host.org/x").as_deref(), Some("host.org"));
        assert_eq!(url_host("https://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("javascript:alert(1)"), None);
        assert_eq!(url_host("file:///etc/passwd"), None);
        assert_eq!(url_host("https:///nohost"), None);

        assert!(is_http_url("https://a.b"));
        assert!(!is_http_url("ftp://a.b"));

        assert!(is_telegram_link("https://t.me/durov"));
        assert!(is_telegram_link("http://telegram.me/x"));
        assert!(is_telegram_link("https://sub.t.me/x"));
        assert!(!is_telegram_link("https://evilt.me/x"));
        assert!(!is_telegram_link("https://t.me.evil.com/x"));
        assert!(!is_telegram_link("tg://resolve?domain=x"));
    }

    #[test]
    fn tg_links() {
        assert_eq!(tg_link_from_path("/durov").as_deref(), Some("https://t.me/durov"));
        assert_eq!(
            tg_link_from_path("/bot?start=abc").as_deref(),
            Some("https://t.me/bot?start=abc")
        );
        assert_eq!(tg_link_from_path("durov"), None);
        assert_eq!(tg_link_from_path("//evil.com"), None);
        assert_eq!(tg_link_from_path("/a\nb"), None);
        assert_eq!(tg_link_from_path(""), None);
    }

    #[test]
    fn file_name_sanitizing() {
        assert_eq!(sanitize_file_name("report.pdf"), "report.pdf");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_file_name("a\u{0}b\nc.txt"), "abc.txt");
        assert_eq!(sanitize_file_name(""), "file");
        assert_eq!(sanitize_file_name("/"), "file");
        assert_eq!(sanitize_file_name(&"a".repeat(500)).len(), 200);
    }


    #[test]
    fn navigation_classification() {
        use NavigationDecision::*;
        assert_eq!(classify_navigation("https://app.example/x", false), Allow);
        assert_eq!(
            classify_navigation("https://app.example/x", true),
            OpenExternal("https://app.example/x".into())
        );
        assert_eq!(
            classify_navigation("https://t.me/bot?start=1", false),
            OpenTelegram("https://t.me/bot?start=1".into())
        );
        assert_eq!(
            classify_navigation("tg://resolve?domain=x", false),
            OpenTelegram("tg://resolve?domain=x".into())
        );
        assert_eq!(classify_navigation("about:blank", false), Allow);
        assert_eq!(classify_navigation("blob:https://a.b/uuid", false), Allow);
        assert_eq!(classify_navigation("about:blank", true), Block);
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "ftp://a.b", "mailto:a@b.c", ""] {
            assert_eq!(classify_navigation(bad, false), Block, "{bad}");
            assert_eq!(classify_navigation(bad, true), Block, "{bad}");
        }
    }

    #[test]
    fn mnemonics_are_escaped() {
        assert_eq!(escape_mnemonic("snake_case_label"), "snake__case__label");
        assert_eq!(escape_mnemonic("plain"), "plain");
    }

    #[test]
    fn unique_paths() {
        let dir = std::env::temp_dir().join(format!("tg-adw-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a (1).txt"));
        std::fs::write(dir.join("a (1).txt"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "a.txt"), dir.join("a (2).txt"));
        std::fs::write(dir.join("noext"), b"x").unwrap();
        assert_eq!(unique_file_path(&dir, "noext"), dir.join("noext (1)"));
        // Traversal attempts stay inside `dir`.
        assert_eq!(unique_file_path(&dir, "../../evil"), dir.join("evil"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
