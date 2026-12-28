//! Read scenario flags once.
use std::{collections::HashSet, sync::OnceLock};

pub(super) fn language() -> salve_i18n::Language {
    salve_i18n::Language::ALL.iter().copied().find(|language| flag(language.tag())).unwrap_or_default()
}

pub(super) fn flag(name: &str) -> bool {
    static FLAGS: OnceLock<HashSet<String>> = OnceLock::new();
    FLAGS
        .get_or_init(|| {
            let extra = std::env::var("SALVE_DEMO").unwrap_or_default();
            std::env::args().skip(1).chain(extra.split_whitespace().map(str::to_owned)).collect()
        })
        .contains(name)
}
