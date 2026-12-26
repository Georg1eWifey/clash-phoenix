use gpui::SharedString;
use phoenix_logging::{Type, logging};
use std::{cell::RefCell, collections::HashMap};

type SectionMap = HashMap<String, SharedString>;

const KEYS: &[&str] = include!(concat!(env!("OUT_DIR"), "/locale_keys.rs"));

// Slice ordering is not const yet. Compare the first differing byte, then lengths for prefixes.
pub(super) const fn validate_key(key: &'static str) -> &'static str {
    let bytes = key.as_bytes();
    let (mut low, mut high) = (0, KEYS.len());
    while low < high {
        let mid = low + (high - low) / 2;
        let candidate = KEYS[mid].as_bytes();
        let mut i = 0;
        while i < bytes.len() && i < candidate.len() && bytes[i] == candidate[i] {
            i += 1;
        }
        if i == bytes.len() && i == candidate.len() {
            return key;
        }
        if i == bytes.len() || (i < candidate.len() && bytes[i] < candidate[i]) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    #[allow(clippy::panic)]
    {
        panic!("unknown English locale key")
    }
}

macro_rules! t {
    ($key:literal $(,)?) => {{
        const KEY: &str = $crate::ui::locale::validate_key($key);
        $crate::ui::locale::tr_dynamic(KEY)
    }};
}
pub(super) use t;

#[derive(Default)]
struct Catalog {
    language: String,
    sections: HashMap<String, SectionMap>,
    fallback_sections: HashMap<String, SectionMap>,
}

fn translation(sections: &mut HashMap<String, SectionMap>, language: &str, key: &str) -> Option<SharedString> {
    let (section, path) = key.split_once('.')?;
    let map = match sections.get(section) {
        Some(map) => map,
        None => sections
            .entry(section.to_owned())
            .or_insert_with(|| load_section(language, section)),
    };
    map.get(path).filter(|text| !text.is_empty()).cloned()
}

impl Catalog {
    fn english(&mut self, key: &str) -> Option<SharedString> {
        translation(&mut self.fallback_sections, "en", key)
    }

    fn active(&mut self, key: &str) -> Option<SharedString> {
        if self.language == "en" {
            return None;
        }
        translation(&mut self.sections, &self.language, key)
    }

    fn resolve(&mut self, key: &str) -> SharedString {
        self.active(key)
            .or_else(|| self.english(key))
            .unwrap_or_else(|| key.to_owned().into())
    }
}

thread_local! {
    static CATALOG: RefCell<Catalog> = RefCell::default();
}

pub(super) fn select(language: Option<&str>) {
    let language = phoenix_i18n::current_language(language);
    CATALOG.with_borrow_mut(|catalog| {
        if catalog.language != language {
            catalog.language = language.into_owned();
            catalog.sections.clear();
        }
    });
}

/// The code of the selected interface language, such as `zhtw`.
#[cfg(windows)]
pub(super) fn language() -> String {
    CATALOG.with_borrow(|catalog| catalog.language.clone())
}

fn source(language: &str, section: &str) -> Option<&'static [u8]> {
    include!(concat!(env!("OUT_DIR"), "/locales.rs"))
}

fn decode_section(bytes: &[u8]) -> Result<SectionMap, String> {
    let json = super::style::inflate(bytes).map_err(|err| format!("decompress failed: {err}"))?;
    let raw: HashMap<String, String> = serde_json::from_slice(&json).map_err(|err| format!("parse failed: {err}"))?;
    Ok(raw
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key, SharedString::from(value)))
        .collect())
}

fn load_section(language: &str, section: &str) -> SectionMap {
    let Some(bytes) = source(language, section) else {
        return HashMap::new();
    };
    match decode_section(bytes) {
        Ok(map) => map,
        Err(err) => {
            logging!(warn, Type::Window, "Failed to load locale {language}/{section}: {err}");
            HashMap::new()
        }
    }
}

/// The English index is independent of the chosen interface language.
pub(crate) fn en_text(key: &str) -> SharedString {
    CATALOG
        .with_borrow_mut(|catalog| catalog.english(key))
        .unwrap_or_else(|| key.to_owned().into())
}

/// Runtime keys fall back to the English text, then the key itself.
pub(crate) fn tr_dynamic(key: &str) -> SharedString {
    CATALOG.with_borrow_mut(|catalog| catalog.resolve(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_and_dynamic_keys_share_translations_and_english_is_stable() {
        select(Some("zh-CN"));
        let key = "layout.components.navigation.tabs.proxies";
        let translated = t!("layout.components.navigation.tabs.proxies");
        assert_eq!(translated, tr_dynamic(key));
        assert_ne!(translated, en_text(key));
        assert_eq!(en_text(key), "Proxies");
        assert_eq!(tr_dynamic("unknown.path"), "unknown.path");
        assert_eq!(en_text("malformed"), "malformed");
        select(Some("en"));
        assert_eq!(t!("layout.components.navigation.tabs.proxies"), "Proxies");
        for key in KEYS {
            assert_eq!(validate_key(key), *key);
        }
    }

    #[test]
    fn translates_after_switching_languages_without_reusing_the_old_section() {
        select(Some("en"));
        let key = "layout.components.navigation.tabs.proxies";
        assert_eq!(t!("layout.components.navigation.tabs.proxies"), "Proxies");
        select(Some("zh-CN"));
        assert_ne!(tr_dynamic(key), "Proxies");
        assert_eq!(tr_dynamic("layout.tests.missing"), "layout.tests.missing");
        select(Some("en"));
        assert_eq!(t!("layout.components.navigation.tabs.proxies"), "Proxies");
    }

    #[test]
    fn falls_back_per_key_to_english_only_when_missing_or_empty() {
        let mut partial = SectionMap::new();
        partial.insert("components.navigation.tabs.home".to_owned(), "Inicio".into());
        partial.insert("components.navigation.tabs.logs".to_owned(), "".into());

        let mut catalog = Catalog {
            language: "es".to_owned(),
            sections: HashMap::from([("layout".to_owned(), partial)]),
            fallback_sections: HashMap::new(),
        };

        assert_eq!(catalog.resolve("layout.components.navigation.tabs.home"), "Inicio");
        assert!(catalog.fallback_sections.is_empty());

        assert_eq!(catalog.resolve("layout.components.navigation.tabs.proxies"), "Proxies");
        assert!(catalog.fallback_sections.contains_key("layout"));

        assert_eq!(catalog.resolve("layout.components.navigation.tabs.logs"), "Logs");
        assert_eq!(catalog.resolve("layout.tests.missing"), "layout.tests.missing");
        assert_eq!(catalog.resolve("no_section_separator"), "no_section_separator");
    }

    #[test]
    fn decompresses_and_roundtrips_bundled_locale_section() -> Result<(), String> {
        let bytes = source("en", "layout").ok_or_else(|| "missing en/layout".to_owned())?;
        let map = decode_section(bytes)?;
        assert_eq!(
            map.get("components.navigation.tabs.proxies").map(SharedString::as_str),
            Some("Proxies")
        );
        Ok(())
    }
}
