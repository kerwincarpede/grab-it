use unicode_normalization::UnicodeNormalization;

pub fn is_unspaced(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x109F
            | 0x1780..=0x17FF
            | 0x3000..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2FFFF
    )
}

fn is_wide_punctuation(c: char) -> bool {
    matches!(
        c as u32,
        0x3001..=0x3004
            | 0x3008..=0x3020
            | 0x3030
            | 0x30FB
            | 0xFF01..=0xFF0F
            | 0xFF1A..=0xFF20
            | 0xFF3B..=0xFF40
            | 0xFF5B..=0xFF65
    )
}

pub fn runs_on(text: &str, next: &str) -> bool {
    let (Some(before), Some(after)) = (text.chars().next_back(), next.chars().next()) else {
        return false;
    };
    (is_unspaced(before) && is_unspaced(after))
        || is_wide_punctuation(before)
        || is_wide_punctuation(after)
}

fn is_variation_selector(c: char) -> bool {
    matches!(c as u32, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

pub const SEARCH_BREAK: char = '\u{200B}';

pub fn split_for_search(text: &str) -> String {
    let mut split = String::with_capacity(text.len());
    let mut before: Option<char> = None;
    for c in text.nfc() {
        let apart = |c: char| is_unspaced(c) || is_variation_selector(c);
        if before.is_some_and(|before| apart(before) || apart(c)) {
            split.push(SEARCH_BREAK);
        }
        split.push(c);
        before = Some(c);
    }
    split
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unspaced_text_is_split_for_search() {
        assert_eq!(split_for_search("Total due"), "Total due");
        assert_eq!(
            split_for_search("第2026年 a"),
            "第\u{200B}2026\u{200B}年\u{200B} a"
        );
    }

    #[test]
    fn unspaced_text_and_wide_punctuation_run_on() {
        for (text, next) in [
            ("日", "本"),
            ("好", "，"),
            ("ok", "。"),
            ("《", "Rust"),
            ("ส", "วั"),
            ("𠮷", "野"),
        ] {
            assert!(runs_on(text, next), "{text} {next}");
        }
        for (text, next) in [
            ("Hello,", "world"),
            ("日本", "Rust"),
            ("Rust", "日本"),
            ("안녕", "세계"),
            ("", "日"),
        ] {
            assert!(!runs_on(text, next), "{text} {next}");
        }
    }
}
