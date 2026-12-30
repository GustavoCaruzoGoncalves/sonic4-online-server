//! Checks on text that players publish. Everything is plain text; no client renders markup.

use crate::errors::{ApiError, ApiResult};

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Publish,
    /// Plausible, but a moderator should look first.
    Review,
}

/// Trims, normalises line breaks and drops invisible characters used to disguise text
/// (control characters, zero-width marks, bidirectional overrides).
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0;
    for c in text.replace("\r\n", "\n").chars() {
        let hidden = (c.is_control() && c != '\n')
            || matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
        if hidden {
            continue;
        }
        newlines = if c == '\n' { newlines + 1 } else { 0 };
        if newlines <= 2 {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// A single line: names and titles.
pub fn clean_line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn has_markup(text: &str) -> bool {
    // "<3" and "a < b" are fine; "<b", "</b" and "<!--" are not.
    text.as_bytes()
        .windows(2)
        .any(|w| w[0] == b'<' && (w[1].is_ascii_alphabetic() || w[1] == b'/' || w[1] == b'!'))
}

pub fn check(field: &str, text: &str) -> ApiResult<Verdict> {
    if has_markup(text) {
        return Err(ApiError::field(field, "HTML is not allowed"));
    }
    let lower = text.to_lowercase();
    if ["javascript:", "data:text", "vbscript:", "file://"]
        .iter()
        .any(|s| lower.contains(s))
    {
        return Err(ApiError::field(field, "this kind of link is not allowed"));
    }
    let links = lower.matches("http://").count()
        + lower.matches("https://").count()
        + lower.matches("www.").count();
    if links > 3 {
        return Err(ApiError::field(field, "too many links"));
    }
    if is_repetitive(&lower) {
        return Err(ApiError::field(field, "the text is too repetitive"));
    }
    Ok(if links > 0 {
        Verdict::Review
    } else {
        Verdict::Publish
    })
}

fn is_repetitive(text: &str) -> bool {
    let mut run = 0;
    let mut last = '\0';
    for c in text.chars() {
        run = if c == last { run + 1 } else { 1 };
        last = c;
        if run > 12 && !c.is_whitespace() {
            return true;
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let distinct: std::collections::HashSet<_> = words.iter().collect();
    words.len() >= 12 && distinct.len() * 5 < words.len()
}

/// What counts as "the same comment again": case, spaces and punctuation do not matter.
pub fn fingerprint(text: &str) -> Vec<u8> {
    let key: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    // Emoji-only comments have no letters; compare those as they are.
    super::tokens::sha256(if key.is_empty() {
        text.as_bytes()
    } else {
        key.as_bytes()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_markup_and_scripts() {
        for bad in [
            "<script>alert(1)</script>",
            "x <img src=x onerror=y>",
            "</b>",
            "<!-- a",
            "see javascript:alert(1)",
        ] {
            assert!(check("body", bad).is_err(), "{bad}");
        }
        for ok in [
            "I <3 this",
            "a < b and c > d",
            "Splash Hill é ótimo!",
            "ソニック最高",
        ] {
            assert_eq!(check("body", ok).unwrap(), Verdict::Publish, "{ok}");
        }
    }

    #[test]
    fn links_wait_for_review_and_spam_is_refused() {
        assert_eq!(
            check("body", "guide: https://example.com").unwrap(),
            Verdict::Review
        );
        assert!(check("body", &"https://a.b ".repeat(4)).is_err());
        assert!(check("body", "aaaaaaaaaaaaaaaaaaaa").is_err());
        assert!(check("body", &"buy now ".repeat(10)).is_err());
    }

    #[test]
    fn clean_drops_invisible_characters() {
        assert_eq!(clean("  a\u{202E}b\u{0}c\r\n\r\n\r\n\r\nd "), "abc\n\nd");
        assert_eq!(clean_line("a \n b"), "a b");
        assert_eq!(fingerprint("Hello, World!"), fingerprint("hello world"));
    }
}
