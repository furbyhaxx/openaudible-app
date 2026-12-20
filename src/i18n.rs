//! Compile-time-checked localization catalog (English + German) backed by `hobel-i18n`.

use std::fmt::Display;

use hobel_i18n::{I18n, Key, PluralKey};
use serde::{Deserialize, Serialize};

mod generated {
    include!(concat!(env!("OUT_DIR"), "/i18n.rs"));
}

pub use generated::{CATALOG, KEYS, PLURALS};

pub static I18N: I18n = I18n::new(&CATALOG);

#[cfg(target_arch = "wasm32")]
const DE_JSON: &str = include_str!("../i18n/app/de.json");

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum LanguageMode {
    #[default]
    System,
    English,
    German,
}

impl LanguageMode {
    pub const ALL: [Self; 3] = [Self::System, Self::English, Self::German];

    pub fn index(self) -> usize {
        match self {
            Self::System => 0,
            Self::English => 1,
            Self::German => 2,
        }
    }
}

/// Formats a display value without changing storage or control identifiers.
pub(crate) fn decimal(value: f32, places: usize) -> String {
    let mut value = format!("{value:.places$}");
    if I18N.find_locale("de") == Some(I18N.locale())
        && let Some(i) = value.find('.')
    {
        value.replace_range(i..=i, ",");
    }
    value
}

/// Applies the user's language setting (or negotiates against OS/browser preferred languages).
pub fn sync_locale(mode: LanguageMode, system_languages: &[String]) {
    let idx = match mode {
        LanguageMode::English => I18N.find_locale("en").unwrap_or(0),
        LanguageMode::German => I18N.find_locale("de").unwrap_or(0),
        LanguageMode::System => {
            if !system_languages.is_empty() {
                I18N.negotiate(system_languages.iter().map(String::as_str))
            } else {
                let detected = hobel_i18n::system_languages();
                I18N.negotiate(detected.iter().map(String::as_str))
            }
        }
    };
    #[cfg(target_arch = "wasm32")]
    if idx == 1 && !CATALOG.present(1) {
        let _ = CATALOG.load_json(1, DE_JSON);
    }
    I18N.set_locale(idx);
}

#[inline]
pub fn text(key: Key) -> &'static str {
    I18N.text(key)
}

#[inline]
pub fn format(key: Key, args: &[(&str, &dyn Display)]) -> String {
    I18N.format(key, args)
}

#[inline]
pub fn plural(key: PluralKey, count: usize) -> String {
    I18N.plural_format(key, count as u64, &[])
}

#[macro_export]
macro_rules! t {
    ($key:literal) => {{
        const KEY: ::hobel_i18n::Key = ::hobel_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::text(KEY)
    }};
}

#[macro_export]
macro_rules! tf {
    ($key:literal, $($name:literal => $val:expr),+ $(,)?) => {{
        const KEY: ::hobel_i18n::Key = ::hobel_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::format(KEY, &[$(($name, &$val)),+])
    }};
}

#[macro_export]
macro_rules! tp {
    ($base:literal, $count:expr) => {{
        const KEY: ::hobel_i18n::PluralKey =
            ::hobel_i18n::PluralKey::named($crate::i18n::PLURALS, $base);
        $crate::i18n::plural(KEY, $count)
    }};
}
