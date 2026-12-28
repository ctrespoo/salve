//! Built-in locales. Catalogs are validated at compile time and never fetched at runtime.

include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateOrder {
    DayFirst,
    MonthFirst,
    YearFirst,
}

struct Locale {
    tag: &'static str,
    name: &'static str,
    translated: usize,
    twelve_hour: bool,
    date: DateOrder,
    verification: &'static [(char, &'static str)],
    texts: Texts,
}

/// Index into the compiled catalog. Only the language tag is persisted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language(usize);

impl Default for Language {
    fn default() -> Self {
        Self::PT_BR
    }
}

impl Language {
    /// Match a saved tag or a system locale. Prefer an exact match, then a less
    /// specific tag. Portuguese variants default to Brazil. Other unknown locales
    /// get English, while an absent preference retains the project's default.
    pub fn from_setting(tag: Option<&str>) -> Self {
        let Some(raw) = tag else { return Self::default() };
        let normalized;
        let mut tag = raw.trim();
        if tag.contains('_') {
            normalized = tag.replace('_', "-");
            tag = &normalized;
        }
        loop {
            if let Some(lang) = Self::ALL.iter().copied().find(|l| l.tag().eq_ignore_ascii_case(tag)) {
                return lang;
            }
            let Some((prefix, _)) = tag.rsplit_once(['-', '_']) else { break };
            tag = prefix;
        }
        if tag.eq_ignore_ascii_case("pt") {
            return Self::PT_BR;
        }
        Self::ALL
            .iter()
            .copied()
            .find(|l| l.tag().split_once('-').is_some_and(|(base, _)| base.eq_ignore_ascii_case(tag)))
            .unwrap_or(Self::EN)
    }

    /// Translated messages with compile-time field names.
    pub fn texts(self) -> &'static Texts {
        &LOCALES[self.0].texts
    }
    /// Native display name for the language picker.
    pub fn name(self) -> &'static str {
        LOCALES[self.0].name
    }
    /// Language tag used in preferences and by the platform.
    pub fn tag(self) -> &'static str {
        LOCALES[self.0].tag
    }
    /// Percentage of interface messages supplied by this catalog. Missing
    /// community translations use the English entry at compile time.
    pub fn coverage(self) -> usize {
        100 * LOCALES[self.0].translated / MESSAGE_COUNT
    }

    /// Whether times include an AM or PM marker.
    pub fn twelve_hour(self) -> bool {
        LOCALES[self.0].twelve_hour
    }
    /// Order of the components of a short calendar date.
    pub fn date_order(self) -> DateOrder {
        LOCALES[self.0].date
    }
}

#[test]
fn every_language_round_trips_by_tag() {
    for &language in Language::ALL {
        assert_eq!(Language::from_setting(Some(language.tag())), language);
        assert!(!language.name().is_empty());
    }
    assert_eq!(Language::EN.coverage(), 100);
    assert_eq!(Language::PT_BR.coverage(), 100);
    assert_eq!(Language::from_setting(Some(" PT_BR ")), Language::PT_BR);
    assert_eq!(Language::from_setting(None), Language::PT_BR);
    assert_eq!(Language::from_setting(Some("en-x-salve")), Language::EN);
    assert_eq!(Language::from_setting(Some("pt-BR-x-salve")), Language::PT_BR);
    assert_eq!(Language::from_setting(Some("PT-br")), Language::PT_BR);
    assert_eq!(Language::from_setting(Some("unknown")), Language::EN);
}

impl Language {
    /// Keep the SAS symbols and order from the SDK. Translate only their captions.
    pub fn emoji_name<'a>(self, symbol: &str, english: &'a str) -> &'a str {
        if let Some(ch) = symbol.chars().next()
            && let Some((_, name)) = LOCALES[self.0].verification.iter().find(|(c, _)| *c == ch)
        {
            return name;
        }
        english
    }
}

#[test]
fn device_labels_handle_variation_selectors_and_unknown_symbols() {
    assert_eq!(Language::PT_BR.emoji_name("❤️", "Heart"), "Coração");
    assert_eq!(Language::EN.emoji_name("🐙", "Octopus"), "Octopus");
    assert_eq!(Language::PT_BR.emoji_name("🪵", "Log"), "Log");
}
