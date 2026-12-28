//! Shared search normalization. Keep original strings for display and transmission.
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Case-insensitive, accent-insensitive search. Drop combining accents but retain
/// vowel signs in scripts such as Devanagari, where they change the word.
pub fn search_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    let mut latin = false;
    text.nfd()
        .filter(move |&c| {
            if matches!(c, '\u{fe00}'..='\u{fe0f}') {
                return false;
            }
            if is_combining_mark(c) {
                return !latin;
            }
            latin = c.is_ascii_alphabetic()
                || matches!(c,
                '\u{00c0}'..='\u{024f}' | '\u{1e00}'..='\u{1eff}');
            true
        })
        .flat_map(char::to_lowercase)
}

/// Normalized comparison key for chat, contact and message searches.
pub fn search_key(text: &str) -> String {
    if text.is_ascii() { text.to_ascii_lowercase() } else { search_chars(text).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_filter_and_history_use_the_same_unicode_rules() {
        for (source, expected) in [
            ("Conceição", "conceicao"),
            ("Niño", "nino"),
            ("SÃO JOÃO", "sao joao"),
            ("Dvořák", "dvorak"),
            ("YẾN", "yen"),
            ("YÊ\u{301}N", "yen"),
            ("İzmir", "izmir"),
            ("КИЇВ", "киі\u{308}в"),
            ("⚽️", "⚽"),
        ] {
            assert_eq!(search_key(source), expected);
        }
        assert_ne!(search_key("कल"), search_key("काल"));
        assert_ne!(search_key("И"), search_key("Й"));
        assert_ne!(search_key("あ"), search_key("い"));
    }
}
