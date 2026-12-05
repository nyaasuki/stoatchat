//! Substring search for scripts without word boundaries (fork addition)
//!
//! MongoDB's text index splits words on whitespace and punctuation, so a
//! Chinese / Japanese / Korean sentence becomes a single "word" and searching
//! for part of it returns nothing. Queries containing CJK characters are
//! therefore matched with case-insensitive substring regexes instead.
//!
//! Query syntax mirrors MongoDB `$text` where it makes sense:
//! - terms are separated by whitespace and must **all** appear
//! - `"quoted phrase"` is matched as one term
//! - `-term` excludes messages containing the term

/// A single search term
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTerm {
    /// Text to look for
    pub text: String,
    /// Whether messages containing this text should be excluded
    pub negated: bool,
}

/// Whether the character belongs to a script that is written without spaces
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2FDF     // CJK radicals, Kangxi radicals
        | 0x3000..=0x303F   // CJK symbols and punctuation
        | 0x3040..=0x30FF   // Hiragana, Katakana
        | 0x3100..=0x312F   // Bopomofo
        | 0x3130..=0x318F   // Hangul compatibility Jamo
        | 0x31A0..=0x31FF   // Bopomofo extended, Katakana extensions
        | 0x3400..=0x4DBF   // CJK unified ideographs extension A
        | 0x4E00..=0x9FFF   // CJK unified ideographs
        | 0xAC00..=0xD7AF   // Hangul syllables
        | 0xF900..=0xFAFF   // CJK compatibility ideographs
        | 0xFF00..=0xFFEF   // Half-width and full-width forms
        | 0x20000..=0x323AF // CJK unified ideographs extensions B–H
    )
}

/// Whether the query should use substring matching instead of the text index
pub fn needs_substring_search(query: &str) -> bool {
    query.chars().any(is_cjk)
}

/// Split a query into terms
pub fn parse_search_terms(query: &str) -> Vec<SearchTerm> {
    let mut terms = vec![];
    let mut chars = query.chars().peekable();

    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else {
            break;
        };

        let negated = first == '-';
        if negated {
            chars.next();
        }

        let text: String = if chars.peek() == Some(&'"') {
            chars.next();
            let phrase = chars.by_ref().take_while(|c| *c != '"').collect();
            phrase
        } else {
            let mut word = String::new();
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                word.push(c);
            }
            word
        };

        let text = text.trim().to_string();
        if !text.is_empty() {
            terms.push(SearchTerm { text, negated });
        }
    }

    terms
}

/// Check a message's content against the query (used by the reference database)
pub fn content_matches(content: &str, query: &str) -> bool {
    let content = content.to_lowercase();
    let terms = parse_search_terms(query);
    if terms.iter().all(|term| term.negated) {
        // Nothing to look for
        return false;
    }

    terms
        .iter()
        .all(|term| content.contains(&term.text.to_lowercase()) != term.negated)
}

/// Build a MongoDB filter matching the query as substrings of `content`
///
/// Returns `None` if the query has no positive terms.
#[cfg(feature = "mongodb")]
pub fn substring_filter(query: &str) -> Option<bson::Document> {
    let terms = parse_search_terms(query);
    if terms.iter().all(|term| term.negated) {
        return None;
    }

    let conditions: Vec<bson::Document> = terms
        .into_iter()
        .map(|term| {
            let regex = bson::Regex {
                pattern: regex::escape(&term.text),
                options: "i".to_string(),
            };

            if term.negated {
                bson::doc! { "content": { "$not": regex } }
            } else {
                bson::doc! { "content": regex }
            }
        })
        .collect();

    Some(bson::doc! { "$and": conditions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(text: &str, negated: bool) -> SearchTerm {
        SearchTerm {
            text: text.to_string(),
            negated,
        }
    }

    #[test]
    fn detects_cjk() {
        assert!(needs_substring_search("原神"));
        assert!(needs_substring_search("play げんしん"));
        assert!(needs_substring_search("한국어"));
        assert!(!needs_substring_search("hello world"));
        assert!(!needs_substring_search("café -über"));
    }

    #[test]
    fn parses_terms() {
        assert_eq!(
            parse_search_terms("  原神  启动 -崩坏 \"一起 玩\" "),
            vec![
                term("原神", false),
                term("启动", false),
                term("崩坏", true),
                term("一起 玩", false),
            ]
        );
        assert_eq!(parse_search_terms("-\"不要\""), vec![term("不要", true)]);
        assert_eq!(parse_search_terms("\"未闭合"), vec![term("未闭合", false)]);
        assert!(parse_search_terms(" - \"\" ").is_empty());
    }

    #[test]
    fn matches_content() {
        assert!(content_matches("今晚一起玩原神吗", "原神"));
        assert!(content_matches("今晚一起玩原神吗", "一起 原神"));
        assert!(!content_matches("今晚一起玩原神吗", "一起 崩坏"));
        assert!(!content_matches("今晚一起玩原神吗", "原神 -今晚"));
        assert!(content_matches("Genshin 启动!", "genshin 启动"));
        assert!(!content_matches("今晚一起玩原神吗", "-崩坏"));
    }

    #[cfg(feature = "mongodb")]
    #[test]
    fn escapes_regex() {
        let filter = substring_filter("a.b* 原神 -(x)").unwrap();
        let conditions = filter.get_array("$and").unwrap();
        assert_eq!(conditions.len(), 3);
        let first = conditions[0].as_document().unwrap();
        let Some(bson::Bson::RegularExpression(regex)) = first.get("content") else {
            panic!("expected a regex");
        };
        assert_eq!(regex.pattern, r"a\.b\*");
        assert_eq!(regex.options, "i");
        assert!(substring_filter("-原神").is_none());
    }
}
