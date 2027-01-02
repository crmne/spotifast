//! English source strings for the shared modules. The desktop's catalogs are
//! not compiled in: the TV interface is English only so far.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    English,
}

pub fn gettext(_: Locale, text: &'static str) -> Cow<'static, str> {
    Cow::Borrowed(text)
}
