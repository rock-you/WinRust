//! Count and size a Replace All before asking, then build RichEdit's UTF-16 buffer just once.
use super::codec::MAX;

pub(super) struct Plan<'a> {
    text: &'a str,
    needle: &'a str,
    with: &'a str,
    case: bool,
    pub(super) count: usize,
    units: usize,
}

impl<'a> Plan<'a> {
    pub(super) fn new(text: &'a str, needle: &'a str, with: &'a str, case: bool) -> Option<Self> {
        let mut count = 0;
        let mut removed = 0;
        matches(text, needle, case, |start, end| {
            count += 1;
            removed += text[start..end].encode_utf16().count();
        });
        let original = text.encode_utf16().count();
        let added = with.encode_utf16().count().checked_mul(count)?;
        let units = (original - removed).checked_add(added)?;
        // Use the open limit as a growth budget in UTF-16 units. An already larger draft
        // can still be shortened or edited in place.
        if units > original.max(MAX as usize) { return None; }
        Some(Self { text, needle, with, case, count, units })
    }

    /// Only matches ending before the caret move it. RichEdit counts UTF-16 code units.
    pub(super) fn build(&self, at: usize) -> Option<(Vec<u16>, usize)> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.units + 1).ok()?;
        let (mut copied, mut consumed, mut caret) = (0, 0, at);
        matches(self.text, self.needle, self.case, |start, end| {
            out.extend(self.text[copied..start].encode_utf16());
            out.extend(self.with.encode_utf16());
            consumed += self.text[copied..end].encode_utf16().count();
            if consumed <= at { caret = out.len() + (at - consumed); }
            copied = end;
        });
        out.extend(self.text[copied..].encode_utf16());
        debug_assert_eq!(out.len(), self.units);
        out.push(0);
        Some((out, caret.min(self.units)))
    }
}

fn matches(text: &str, needle: &str, case: bool, mut found: impl FnMut(usize, usize)) {
    let low = |c: char| if case { c } else { c.to_lowercase().next().unwrap_or(c) };
    let n: Vec<char> = needle.chars().map(low).collect();
    if n.is_empty() {
        return;
    }

    // KMP fallback lengths let repeated prefixes reuse comparisons without buffering the document.
    let mut prefix = vec![0; n.len()];
    let mut matched = 0;
    for i in 1..n.len() {
        while matched > 0 && n[i] != n[matched] {
            matched = prefix[matched - 1];
        }
        matched += usize::from(n[i] == n[matched]);
        prefix[i] = matched;
    }

    matched = 0;
    for (i, c) in text.char_indices() {
        let folded = low(c);
        while matched > 0 && folded != n[matched] {
            matched = prefix[matched - 1];
        }
        matched += usize::from(folded == n[matched]);
        if matched == n.len() {
            let end = i + c.len_utf8();
            // Case variants can differ in byte length. Walk back only over this non-overlapping match.
            let (start, _) = text[..end].char_indices().nth_back(n.len() - 1).unwrap();
            found(start, end);
            matched = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_expansion_before_building_the_buffer() {
        let old = "x".repeat(1 << 20);
        assert!(Plan::new(&old, "x", &"a".repeat(128), false).is_none());
        let with = "🙂".repeat(25);
        let plan = Plan::new(&old, "x", &with, false).unwrap();
        assert_eq!((plan.count, plan.units), (old.len(), MAX as usize));
        assert!(Plan::new(&old, "x", &"🙂".repeat(26), false).is_none());
    }

    #[test]
    fn unicode_replacements_use_the_actual_match_width_and_one_terminator() {
        let plan = Plan::new("🙂Kİki!", "ki", "🙂!", false).unwrap();
        let (out, at) = plan.build(6).unwrap();
        assert_eq!(out, "🙂🙂!🙂!!\0".encode_utf16().collect::<Vec<_>>());
        assert_eq!((plan.count, at), (2, 8));
    }
}
