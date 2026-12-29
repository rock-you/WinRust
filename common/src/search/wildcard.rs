//! Search terms with `*` (any run of characters, also none) or `?` (one character). Such a term covers the whole file name.

/// Whether a term needs `wildcard_match`. `*.pdf` does not: the service compares the end of the name. Stars alone ask for nothing.
pub fn is_wildcard(term: &str) -> bool {
    term.strip_prefix('*').unwrap_or(term).contains(['*', '?']) && term.contains(|c| c != '*')
}

/// `name` against a lowercase `term`. An ASCII name is compared without being copied: the service asks this for every file.
pub fn wildcard_match(name: &str, term: &str) -> bool {
    if name.is_ascii() {
        covers(name.bytes().map(|b| b.to_ascii_lowercase() as char), term)
    } else {
        covers(name.to_lowercase().chars(), term)
    }
}

/// Only the last `*` is ever tried again, further to the right, so the time is at most name x term.
fn covers(mut name: impl Iterator<Item = char> + Clone, term: &str) -> bool {
    let mut term = term.chars();
    let mut star = None;
    loop {
        let here = name.clone();
        match (term.next(), name.next()) {
            (Some('*'), _) => {
                name = here;
                star = Some((name.clone(), term.clone()));
            }
            (Some(t), Some(n)) if t == '?' || t == n => {}
            (None, None) => return true,
            (_, None) => return false,
            _ => {
                let Some((from, after)) = &mut star else { return false };
                from.next();
                (name, term) = (from.clone(), after.clone());
            }
        }
    }
}

/// What the results are ranked by: the first piece of text in a term with wildcards, any other term as it is.
pub fn rank_text(term: &str) -> &str {
    if is_wildcard(term) { term.split(['*', '?']).find(|p| !p.is_empty()).unwrap_or("") } else { term }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_term_covers_the_whole_name() {
        for (name, term, want) in [
            ("Report 1.PDF", "report*.pdf", true), ("my report.pdf", "report*.pdf", false), ("report.pdf.bak", "report*.pdf", false),
            ("Final Report.doc", "*report*", true), ("report", "*report*", true), ("repot", "*report*", false),
            ("img_1.jpg", "img_?.jpg", true), ("img_.jpg", "img_?.jpg", false), ("img_12.jpg", "img_?.jpg", false),
            ("a.b.c.txt", "*.*.txt", true), ("readme", "*.*", false), ("ab", "ab*", true), ("ab", "?*?", true), ("a", "?*?", false),
            ("abcabd", "*ab?", true), ("aXbXc", "a*b*c", true), ("aXcXb", "a*b*c", false), ("", "?", false),
            ("ÄPFEL.txt", "äpf*", true), ("報告🍎.txt", "報??.txt", true), ("a.txt", "é*", false), ("é", "?", true),
        ] {
            assert_eq!(wildcard_match(name, term), want, "{name} {term}");
        }
        assert!(!wildcard_match(&"a".repeat(255), &format!("{}b", "*a".repeat(120))), "answers at once");
    }

    #[test]
    fn plain_terms_and_name_ends_are_no_wildcards() {
        for t in ["", "report", ".pdf", "*.pdf", "*", "**", "***"] {
            assert!(!is_wildcard(t), "{t}");
            assert_eq!(rank_text(t), t);
        }
        for (t, text) in [("report*.pdf", "report"), ("*my*", "my"), ("img_?.jpg", "img_"), ("*.*", "."), ("?", ""), ("*?", "")] {
            assert!(is_wildcard(t), "{t}");
            assert_eq!(rank_text(t), text);
        }
    }
}
