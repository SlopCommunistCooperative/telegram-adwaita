//! Unified deep-link resolver for `tg://` and `t.me/...` links.
//!
//! Pure, GTK-widget-free resolution layer that turns URLs and TDLib
//! `InternalLinkType` values into typed [`NavigationIntent`] outcomes for
//! the UI navigation coordinator to execute on the GTK main thread.
//!
//! Reference: Unigram `MessageHelper.GetInternalLinkType` / `OpenTelegramUrl`.

#![allow(dead_code)]

mod parser;
mod router;

pub(crate) use self::parser::sanitize_external_url;
pub(crate) use self::router::ConfirmAction;
pub(crate) use self::router::ConfirmNavigation;
pub(crate) use self::router::LinkContext;
pub(crate) use self::router::LinkResolver;
pub(crate) use self::router::NavigationIntent;
pub(crate) use self::router::WebAppRequest;
