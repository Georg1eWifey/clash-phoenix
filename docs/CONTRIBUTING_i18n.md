# Localizing Clash Phoenix

The GPUI interface reads [desktop/locales](../desktop/locales). English is the
reference catalog. The first component in a key such as `home.page.title`
names the JSON file, and the remaining components select nested fields.
Reuse `shared.json` for common actions and labels. Keep identifiers stable.
Write the localized text in the user's language and preserve placeholders,
units, keyboard labels and product names.

[desktop/build.rs](../desktop/build.rs) indexes the files at build time.
The [language catalog](../desktop/src/ui/locale.rs) loads each section when
the UI first needs it and clears its cache on language changes. GPUI strings
have an English fallback. Add each new key to all shipped languages.
Backend notifications and tray text use the [YAML catalogs](../crates/clash-verge-i18n/locales)
and the language mapping in [clash-verge-i18n](../crates/clash-verge-i18n).

1. Update the matching JSON or YAML entries, preserving interpolation names.
2. Run `cargo xtask check locales` and `cargo test --locked -p clash-verge-i18n`.
3. Build the desktop client and switch languages without restarting. Check the
   new text at the minimum window size and test search in both English and
   the selected language. Verify that dialogs, menu actions and status
   messages still fit.
4. Describe the affected view and include only screenshots with test data.
