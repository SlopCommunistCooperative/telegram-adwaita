use gettextrs::gettext;
use gettextrs::ngettext;

use crate::utils;

// Module taken from Fractal: https://gitlab.gnome.org/GNOME/fractal/-/blob/main/src/i18n.rs

/// Like `gettext`, but replaces named variables with the given dictionary.
///
/// The expected format to replace is `{name}`, where `name` is the first string
/// in the dictionary entry tuple.
pub(crate) fn gettext_f(msgid: &str, args: &[(&str, &str)]) -> String {
    let s = gettext(msgid);
    utils::freplace(s, args)
}

/// Like `ngettext`, but replaces named variables with the given dictionary.
///
/// The expected format to replace is `{name}`, where `name` is the first string
/// in the dictionary entry tuple.
pub fn ngettext_f(msgid: &str, msgid_plural: &str, n: u32, args: &[(&str, &str)]) -> String {
    let s = ngettext(msgid, msgid_plural, n);
    utils::freplace(s, args)
}

/// Replaces `{}` placeholders sequentially in a translated `gettext` string.
pub(crate) fn gettext_positional(msgid: &str, args: &[String]) -> String {
    let mut s = gettext(msgid);
    for arg in args {
        s = s.replacen("{}", arg, 1);
    }
    s
}

#[macro_export]
macro_rules! gettext_fmt {
    ($msgid:expr $(, $arg:expr)* $(,)?) => {
        $crate::i18n::gettext_positional($msgid, &[$(::std::string::ToString::to_string(&$arg)),*])
    };
}
