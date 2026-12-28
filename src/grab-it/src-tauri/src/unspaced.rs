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

#[cfg(test)]
mod tests {
    use super::*;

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
