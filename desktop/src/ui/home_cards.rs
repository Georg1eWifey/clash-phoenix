use super::locale::validate_key;

/// (Stored key, checked label key, default visibility) in dashboard order.
pub(super) const HOME_CARDS: [(&str, &str, bool); 9] = [
    ("profile", validate_key("home.page.settings.cards.profile"), true),
    ("proxy", validate_key("home.page.settings.cards.currentProxy"), true),
    ("network", validate_key("home.page.settings.cards.network"), true),
    ("mode", validate_key("home.page.settings.cards.proxyMode"), true),
    ("traffic", validate_key("home.page.settings.cards.traffic"), true),
    ("test", validate_key("home.page.settings.cards.tests"), true),
    ("ip", validate_key("home.page.settings.cards.ip"), true),
    ("clashinfo", validate_key("home.page.settings.cards.clashInfo"), true),
    ("systeminfo", validate_key("home.page.settings.cards.systemInfo"), true),
];
