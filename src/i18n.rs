use std::{collections::BTreeMap, sync::LazyLock};
type Catalog = BTreeMap<String, String>;

// Keep the locale code stable across releases. New catalogs may omit untranslated keys.
pub const LANGUAGES: &[(&str, &str, &str)] =
    &[("en", "English", include_str!("../locales/en.json"))];
static CATALOGS: LazyLock<Vec<Catalog>> = LazyLock::new(|| {
    LANGUAGES
        .iter()
        .map(|(_, _, data)| serde_json::from_str(data).expect("invalid embedded language file"))
        .collect()
});

#[derive(Clone, Copy, Default)]
pub struct Language(pub usize);
impl Language {
    pub fn load(code: &str) -> Self {
        Self(LANGUAGES.iter().position(|l| l.0 == code).unwrap_or(0))
    }
    pub fn text(self, key: &'static str) -> &'static str {
        CATALOGS[self.0]
            .get(key)
            .or_else(|| CATALOGS[0].get(key))
            .map(String::as_str)
            .unwrap_or(key)
    }
}
#[test]
fn catalogs_are_valid() {
    assert_eq!(Language::load("unknown").text("settings"), "Settings");
    for catalog in CATALOGS.iter() {
        assert!(
            catalog
                .iter()
                .all(|(key, value)| CATALOGS[0].contains_key(key) && !value.is_empty())
        );
    }
}
