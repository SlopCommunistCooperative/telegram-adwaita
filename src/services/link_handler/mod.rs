//! Unified deep-link router for `tg://` and `t.me/...` links.
//!
//! Entry points:
//!
//! * [`open_url`] — opens *any* URL clicked inside the application. Telegram links are
//!   resolved with `getInternalLinkType` and routed to the right UI action, everything else
//!   is handed to the desktop's default handler (via `gtk::UriLauncher`).
//! * [`dispatch_internal_link_type`] — for callers that already hold a resolved
//!   `tdlib::enums::InternalLinkType` (keyboard buttons, Mini Apps `web_app_open_tg_link`).
//! * [`set_web_app_launcher`] — hook registered at integration time by the Mini Apps module,
//!   so that this module has no compile-time dependency on the web view window.
//!
//! Reference: Unigram `MessageHelper.GetInternalLinkType` / `OpenTelegramUrl`.

#![allow(dead_code)]

mod parser;
mod router;

pub(crate) use self::parser::is_telegram_link;
pub(crate) use self::parser::normalize_telegram_url;
pub(crate) use self::parser::parse_local_link;
pub(crate) use self::parser::sanitize_external_url;
pub(crate) use self::parser::LocalLink;
pub(crate) use self::router::dispatch_internal_link_type;
pub(crate) use self::router::open_external_url;
pub(crate) use self::router::open_url;
pub(crate) use self::router::set_web_app_launcher;
pub(crate) use self::router::WebAppRequest;
