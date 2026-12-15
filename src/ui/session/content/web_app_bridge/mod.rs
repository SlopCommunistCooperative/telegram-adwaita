//! Pure (GTK/WebKit independent) helpers of the Telegram Mini Apps JS bridge.
//!
//! Everything in here is plain data in / plain data out so it can be unit-tested without a
//! display: message parsing, `receiveEvent` script generation, theme palettes, color and
//! button parameter parsing, popup validation, storage event routing and URL helpers.

// Consumed by `web_app_window` (only compiled with the `webapps` feature).
#![allow(dead_code)]

mod navigation;
mod popup;
mod protocol;
mod storage;
mod theme;

pub(crate) use self::navigation::*;
pub(crate) use self::popup::*;
pub(crate) use self::protocol::*;
pub(crate) use self::storage::*;
pub(crate) use self::theme::*;
