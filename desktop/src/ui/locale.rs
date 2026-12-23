use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
struct Catalog {
    language: String,
    sections: HashMap<String, Value>,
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

fn source(language: &str, section: &str) -> Option<&'static str> {
    include!(concat!(env!("OUT_DIR"), "/locales.rs"))
}

/// Load only screens actually visited and release the previous language on a switch.
pub(crate) fn tr(key: &str, fallback: &str) -> String {
    let Some((section, path)) = key.split_once('.') else {
        return fallback.to_owned();
    };
    CATALOG
        .with_borrow_mut(|catalog| {
            if !catalog.sections.contains_key(section) {
                let data = source(&catalog.language, section)
                    .or_else(|| source("en", section))
                    .and_then(|data| serde_json::from_str(data).ok())
                    .unwrap_or_default();
                catalog.sections.insert(section.to_owned(), data);
            }
            path.split('.')
                .try_fold(catalog.sections.get(section)?, |node, segment| node.get(segment))?
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| fallback.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_after_switching_languages_without_reusing_the_old_section() {
        select(Some("en"));
        let key = "layout.components.navigation.tabs.proxies";
        assert_eq!(tr(key, ""), "Proxies");
        select(Some("zh-CN"));
        assert_ne!(tr(key, "Proxies"), "Proxies");
        assert_eq!(tr("layout.tests.missing", "fallback"), "fallback");
        select(Some("en"));
        assert_eq!(tr(key, ""), "Proxies");
    }
}
