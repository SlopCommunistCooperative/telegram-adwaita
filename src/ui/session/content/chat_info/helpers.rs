use std::collections::HashSet;

use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

/// A link extracted from a chat message for display in the Links tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtractedLink {
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) snippet: String,
}

/// Formats a byte count into a compact human-readable file size string.
pub(crate) fn format_file_size(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }

    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

/// Formats a duration in seconds as `M:SS` or `H:MM:SS`.
pub(crate) fn format_duration(seconds: i32) -> String {
    let total = seconds.max(0);
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;

    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Formats a TDLib `Birthdate` into a readable date string (e.g. "May 14, 1995" or "May 14").
pub(crate) fn format_birthdate(birthdate: &tdlib::types::Birthdate) -> Option<String> {
    if !(1..=31).contains(&birthdate.day) || !(1..=12).contains(&birthdate.month) {
        return None;
    }

    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month_name = MONTHS[(birthdate.month - 1) as usize];

    if birthdate.year > 0 {
        Some(format!("{} {}, {}", month_name, birthdate.day, birthdate.year))
    } else {
        Some(format!("{} {}", month_name, birthdate.day))
    }
}

/// Formats a supergroup slow mode delay in seconds.
pub(crate) fn format_slow_mode_delay(seconds: i32) -> String {
    if seconds <= 0 {
        return gettext("Off");
    }
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        let mins = seconds / 60;
        let rem = seconds % 60;
        if rem == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {rem}s")
        }
    } else {
        let hours = seconds / 3600;
        let rem_mins = (seconds % 3600) / 60;
        if rem_mins == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {rem_mins}m")
        }
    }
}

/// Formats a Unix timestamp (seconds) into a compact localized date string.
pub(crate) fn format_message_date(unix_timestamp: i32) -> String {
    if unix_timestamp <= 0 {
        return String::new();
    }
    let Ok(dt) = glib::DateTime::from_unix_local(unix_timestamp as i64) else {
        return String::new();
    };
    let same_year = glib::DateTime::now_local()
        .map(|now| now.year() == dt.year())
        .unwrap_or(false);

    let fmt = if same_year { "%b %e" } else { "%b %e, %Y" };
    dt.format(fmt)
        .map(|s| s.trim().replace("  ", " "))
        .unwrap_or_default()
}

/// Slices a UTF-8 string using TDLib's UTF-16 code unit offset and length.
pub(crate) fn slice_utf16(text: &str, offset: i32, length: i32) -> Option<String> {
    if offset < 0 || length <= 0 {
        return None;
    }
    let start = offset as usize;
    let end = start.checked_add(length as usize)?;
    let units: Vec<u16> = text.encode_utf16().collect();
    if end > units.len() {
        return None;
    }
    String::from_utf16(&units[start..end]).ok()
}

/// Ensures a URL has a URI scheme so it can be launched cleanly in a browser.
pub(crate) fn normalize_url_for_open(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("tg://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
    {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

/// Builds a compact single-line snippet from message text.
pub(crate) fn compact_snippet(text: &str, max_chars: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

/// Extracts deduplicated links from a `FormattedText` and optional link preview metadata.
pub(crate) fn extract_links_from_formatted_text(
    formatted: &tdlib::types::FormattedText,
    preview_title: Option<&str>,
    preview_url: Option<&str>,
    preview_description: Option<&str>,
) -> Vec<ExtractedLink> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    let fallback_snippet = preview_description
        .filter(|s| !s.trim().is_empty())
        .map(|s| compact_snippet(s, 140))
        .unwrap_or_else(|| compact_snippet(&formatted.text, 140));

    let clean_preview_title = preview_title.map(str::trim).filter(|s| !s.is_empty());

    for entity in &formatted.entities {
        match &entity.r#type {
            tdlib::enums::TextEntityType::Url => {
                if let Some(raw_url) = slice_utf16(&formatted.text, entity.offset, entity.length) {
                    let raw_url = raw_url.trim().to_string();
                    if raw_url.is_empty() {
                        continue;
                    }
                    let normalized = normalize_url_for_open(&raw_url);
                    if seen.insert(normalized.to_ascii_lowercase()) {
                        let title = clean_preview_title
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| raw_url.clone());
                        results.push(ExtractedLink {
                            url: normalized,
                            title,
                            snippet: fallback_snippet.clone(),
                        });
                    }
                }
            }
            tdlib::enums::TextEntityType::TextUrl(data) => {
                let raw_url = data.url.trim();
                if raw_url.is_empty() {
                    continue;
                }
                let normalized = normalize_url_for_open(raw_url);
                if seen.insert(normalized.to_ascii_lowercase()) {
                    let anchor_text = slice_utf16(&formatted.text, entity.offset, entity.length)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let title = anchor_text
                        .or_else(|| clean_preview_title.map(ToOwned::to_owned))
                        .unwrap_or_else(|| raw_url.to_string());
                    results.push(ExtractedLink {
                        url: normalized,
                        title,
                        snippet: fallback_snippet.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    if let Some(raw_preview_url) = preview_url.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = normalize_url_for_open(raw_preview_url);
        if seen.insert(normalized.to_ascii_lowercase()) {
            let title = clean_preview_title
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| raw_preview_url.to_string());
            results.push(ExtractedLink {
                url: normalized,
                title,
                snippet: fallback_snippet,
            });
        }
    }

    results
}

/// Extracts all URLs from a TDLib message (text, link preview, or media captions).
pub(crate) fn extract_links_from_message(msg: &tdlib::types::Message) -> Vec<ExtractedLink> {
    match &msg.content {
        tdlib::enums::MessageContent::MessageText(data) => {
            let (preview_title, preview_url, preview_desc) = match data.link_preview.as_ref() {
                Some(lp) => {
                    let title = if !lp.title.is_empty() {
                        Some(lp.title.as_str())
                    } else if !lp.site_name.is_empty() {
                        Some(lp.site_name.as_str())
                    } else {
                        None
                    };
                    let url = if !lp.url.is_empty() {
                        Some(lp.url.as_str())
                    } else {
                        None
                    };
                    let desc = if !lp.description.text.is_empty() {
                        Some(lp.description.text.as_str())
                    } else {
                        None
                    };
                    (title, url, desc)
                }
                None => (None, None, None),
            };
            extract_links_from_formatted_text(&data.text, preview_title, preview_url, preview_desc)
        }
        tdlib::enums::MessageContent::MessagePhoto(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        tdlib::enums::MessageContent::MessageVideo(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        tdlib::enums::MessageContent::MessageDocument(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        tdlib::enums::MessageContent::MessageAudio(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        tdlib::enums::MessageContent::MessageAnimation(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        tdlib::enums::MessageContent::MessageVoiceNote(data) => {
            extract_links_from_formatted_text(&data.caption, None, None, None)
        }
        _ => Vec::new(),
    }
}

/// Returns a numeric sort priority for chat member roles (lower comes first).
pub(crate) fn member_role_rank(status: &tdlib::enums::ChatMemberStatus) -> u8 {
    match status {
        tdlib::enums::ChatMemberStatus::Creator(_) => 0,
        tdlib::enums::ChatMemberStatus::Administrator(_) => 1,
        tdlib::enums::ChatMemberStatus::Member(_) => 2,
        tdlib::enums::ChatMemberStatus::Restricted(_) => 3,
        tdlib::enums::ChatMemberStatus::Left => 4,
        tdlib::enums::ChatMemberStatus::Banned(_) => 5,
    }
}

/// Returns a display badge text for privileged or restricted members.
pub(crate) fn member_role_badge(status: &tdlib::enums::ChatMemberStatus) -> Option<String> {
    match status {
        tdlib::enums::ChatMemberStatus::Creator(data) => {
            if !data.custom_title.trim().is_empty() {
                Some(data.custom_title.clone())
            } else {
                Some(gettext("Owner"))
            }
        }
        tdlib::enums::ChatMemberStatus::Administrator(data) => {
            if !data.custom_title.trim().is_empty() {
                Some(data.custom_title.clone())
            } else {
                Some(gettext("Admin"))
            }
        }
        tdlib::enums::ChatMemberStatus::Restricted(_) => Some(gettext("Restricted")),
        _ => None,
    }
}

/// Sorts chat members by role priority (Owner > Admin > Member > Restricted > Left > Banned),
/// then by join date ascending.
pub(crate) fn sort_chat_members(members: &mut [tdlib::types::ChatMember]) {
    members.sort_by_key(|m| (member_role_rank(&m.status), m.joined_chat_date));
}

/// Returns whether a chat is currently muted given its settings and scope default `mute_for`.
pub(crate) fn is_chat_muted(
    settings: &tdlib::types::ChatNotificationSettings,
    scope_default_mute_for: i32,
) -> bool {
    if settings.use_default_mute_for {
        scope_default_mute_for > 0
    } else {
        settings.mute_for > 0
    }
}

/// Splits TDLib `Usernames` (or fallback single username) into `(primary, additional_active)`.
pub(crate) fn split_usernames(
    usernames: Option<&tdlib::types::Usernames>,
    fallback_username: &str,
) -> (Option<String>, Vec<String>) {
    if let Some(u) = usernames {
        let active: Vec<String> = u
            .active_usernames
            .iter()
            .map(|s| s.trim().trim_start_matches('@').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if let Some((first, rest)) = active.split_first() {
            return (Some(first.clone()), rest.to_vec());
        }
        let editable = u.editable_username.trim().trim_start_matches('@');
        if !editable.is_empty() {
            return (Some(editable.to_string()), Vec::new());
        }
    }

    let fb = fallback_username.trim().trim_start_matches('@');
    if !fb.is_empty() {
        (Some(fb.to_string()), Vec::new())
    } else {
        (None, Vec::new())
    }
}

/// Returns the preferred copyable handle or link for a chat quick-action button.
pub(crate) fn copyable_link_for_chat(
    is_private: bool,
    primary_username: Option<&str>,
    invite_link: Option<&str>,
) -> Option<String> {
    if let Some(username) = primary_username.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = username.trim_start_matches('@');
        if is_private {
            return Some(format!("@{clean}"));
        } else {
            return Some(format!("https://t.me/{clean}"));
        }
    }

    invite_link
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Opens a local file using GTK's `FileLauncher`, falling back to `gio::AppInfo`.
pub(crate) fn open_local_file(parent: Option<&gtk::Window>, path: &str) {
    if path.is_empty() {
        return;
    }
    let gio_file = gio::File::for_path(path);
    let uri = gio_file.uri();
    let launcher = gtk::FileLauncher::new(Some(&gio_file));
    launcher.launch(parent, gio::Cancellable::NONE, move |res| {
        if let Err(err) = res {
            if err.matches(gtk::DialogError::Dismissed)
                || err.matches(gio::IOErrorEnum::Cancelled)
            {
                return;
            }
            log::warn!("FileLauncher failed ({err}), falling back to AppInfo");
            if let Err(fallback_err) =
                gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE)
            {
                log::warn!("Failed to open file {uri}: {fallback_err}");
            }
        }
    });
}

/// Opens an external HTTP/HTTPS/tg URI in the default application.
pub(crate) fn open_external_uri(parent: Option<&gtk::Window>, raw_url: &str) {
    let url = normalize_url_for_open(raw_url);
    if url.is_empty() {
        return;
    }
    let fallback_url = url.clone();
    let launcher = gtk::UriLauncher::new(&url);
    launcher.launch(parent, gio::Cancellable::NONE, move |res| {
        if let Err(err) = res {
            log::warn!("UriLauncher failed ({err}), falling back to AppInfo");
            if let Err(fallback_err) =
                gio::AppInfo::launch_default_for_uri(&fallback_url, gio::AppLaunchContext::NONE)
            {
                log::warn!("Failed to open URI {fallback_url}: {fallback_err}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_file_sizes_human_readably() {
        assert_eq!(format_file_size(-10), "0 B");
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_file_size(5 * 1024 * 1024 + 512 * 1024), "5.5 MB");
        assert_eq!(format_file_size(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn formats_durations_correctly() {
        assert_eq!(format_duration(-5), "0:00");
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(9), "0:09");
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(3661), "1:01:01");
        assert_eq!(format_duration(7200), "2:00:00");
    }

    #[test]
    fn formats_birthdates_with_and_without_year() {
        let full = tdlib::types::Birthdate {
            day: 14,
            month: 5,
            year: 1995,
        };
        assert_eq!(format_birthdate(&full), Some("May 14, 1995".to_string()));

        let no_year = tdlib::types::Birthdate {
            day: 1,
            month: 12,
            year: 0,
        };
        assert_eq!(format_birthdate(&no_year), Some("Dec 1".to_string()));

        let invalid = tdlib::types::Birthdate {
            day: 0,
            month: 13,
            year: 2000,
        };
        assert_eq!(format_birthdate(&invalid), None);
    }

    #[test]
    fn formats_slow_mode_delays() {
        assert_eq!(format_slow_mode_delay(10), "10s");
        assert_eq!(format_slow_mode_delay(30), "30s");
        assert_eq!(format_slow_mode_delay(60), "1m");
        assert_eq!(format_slow_mode_delay(90), "1m 30s");
        assert_eq!(format_slow_mode_delay(300), "5m");
        assert_eq!(format_slow_mode_delay(3600), "1h");
        assert_eq!(format_slow_mode_delay(5400), "1h 30m");
    }

    #[test]
    fn extracts_urls_with_utf16_offsets_and_deduplicates() {
        // "🚀 " is 2 UTF-16 code units + 1 space = offset 3
        let text = "🚀 Check example.com and Docs here".to_string();
        let formatted = tdlib::types::FormattedText {
            text,
            entities: vec![
                tdlib::types::TextEntity {
                    offset: 9,  // "example.com"
                    length: 11,
                    r#type: tdlib::enums::TextEntityType::Url,
                },
                tdlib::types::TextEntity {
                    offset: 25, // "Docs"
                    length: 4,
                    r#type: tdlib::enums::TextEntityType::TextUrl(
                        tdlib::types::TextEntityTypeTextUrl {
                            url: "https://docs.rs/gtk4".to_string(),
                        },
                    ),
                },
            ],
        };

        let links = extract_links_from_formatted_text(
            &formatted,
            Some("Example Site"),
            Some("https://example.com"),
            None,
        );

        assert_eq!(links.len(), 2);
        assert_eq!(links[0].url, "https://example.com");
        assert_eq!(links[0].title, "Example Site");
        assert_eq!(links[1].url, "https://docs.rs/gtk4");
        assert_eq!(links[1].title, "Docs");
    }

    #[test]
    fn normalizes_urls_for_opening() {
        assert_eq!(normalize_url_for_open("example.com/a"), "https://example.com/a");
        assert_eq!(normalize_url_for_open("https://t.me/rust"), "https://t.me/rust");
        assert_eq!(normalize_url_for_open("http://localhost:8080"), "http://localhost:8080");
        assert_eq!(normalize_url_for_open("tg://resolve?domain=test"), "tg://resolve?domain=test");
        assert_eq!(normalize_url_for_open("  "), "");
    }

    #[test]
    fn sorts_chat_members_by_role_priority() {
        let make_member = |user_id: i64, joined: i32, status: tdlib::enums::ChatMemberStatus| {
            tdlib::types::ChatMember {
                member_id: tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                    user_id,
                }),
                inviter_user_id: 0,
                joined_chat_date: joined,
                status,
            }
        };

        let mut members = vec![
            make_member(
                1,
                100,
                tdlib::enums::ChatMemberStatus::Member(tdlib::types::ChatMemberStatusMember {
                    member_until_date: 0,
                }),
            ),
            make_member(
                2,
                200,
                tdlib::enums::ChatMemberStatus::Administrator(
                    tdlib::types::ChatMemberStatusAdministrator {
                        custom_title: "Mod".to_string(),
                        can_be_edited: false,
                        rights: tdlib::types::ChatAdministratorRights::default(),
                    },
                ),
            ),
            make_member(
                3,
                300,
                tdlib::enums::ChatMemberStatus::Creator(tdlib::types::ChatMemberStatusCreator {
                    custom_title: String::new(),
                    is_anonymous: false,
                    is_member: true,
                }),
            ),
            make_member(
                4,
                50,
                tdlib::enums::ChatMemberStatus::Administrator(
                    tdlib::types::ChatMemberStatusAdministrator {
                        custom_title: String::new(),
                        can_be_edited: false,
                        rights: tdlib::types::ChatAdministratorRights::default(),
                    },
                ),
            ),
            make_member(
                5,
                10,
                tdlib::enums::ChatMemberStatus::Left,
            ),
        ];

        sort_chat_members(&mut members);

        let ordered_ids: Vec<i64> = members
            .iter()
            .map(|m| match &m.member_id {
                tdlib::enums::MessageSender::User(u) => u.user_id,
                tdlib::enums::MessageSender::Chat(c) => c.chat_id,
            })
            .collect();

        // Creator (3), Admin joined=50 (4), Admin joined=200 (2), Member (1), Left (5)
        assert_eq!(ordered_ids, vec![3, 4, 2, 1, 5]);
        assert_eq!(member_role_badge(&members[0].status), Some("Owner".to_string()));
        assert_eq!(member_role_badge(&members[1].status), Some("Admin".to_string()));
        assert_eq!(member_role_badge(&members[2].status), Some("Mod".to_string()));
        assert_eq!(member_role_badge(&members[3].status), None);
    }

    #[test]
    fn splits_usernames_and_builds_copyable_links() {
        let usernames = tdlib::types::Usernames {
            active_usernames: vec!["primary_u".to_string(), "alt_one".to_string()],
            disabled_usernames: vec![],
            editable_username: "primary_u".to_string(),
            collectible_usernames: vec!["alt_one".to_string()],
        };
        let (primary, extras) = split_usernames(Some(&usernames), "");
        assert_eq!(primary.as_deref(), Some("primary_u"));
        assert_eq!(extras, vec!["alt_one".to_string()]);

        assert_eq!(
            copyable_link_for_chat(true, primary.as_deref(), None),
            Some("@primary_u".to_string())
        );
        assert_eq!(
            copyable_link_for_chat(false, primary.as_deref(), None),
            Some("https://t.me/primary_u".to_string())
        );
        assert_eq!(
            copyable_link_for_chat(false, None, Some("https://t.me/+abcdef")),
            Some("https://t.me/+abcdef".to_string())
        );
    }

    #[test]
    fn detects_chat_mute_state_with_default_fallback() {
        let mut settings = tdlib::types::ChatNotificationSettings::default();
        settings.use_default_mute_for = true;
        settings.mute_for = 0;
        assert!(is_chat_muted(&settings, 3600));
        assert!(!is_chat_muted(&settings, 0));

        settings.use_default_mute_for = false;
        settings.mute_for = 86400;
        assert!(is_chat_muted(&settings, 0));
        settings.mute_for = 0;
        assert!(!is_chat_muted(&settings, 86400));
    }
}
