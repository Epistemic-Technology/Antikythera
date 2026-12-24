//! Substring search for the Oracle-text printer.
//!
//! `render` puts every ability's text through long chains of questions
//! ("does it contain this phrase?", "replace this phrase with that one"),
//! and nearly all of them miss. `str::contains`, `find`, `replace` and
//! `split_once` with a string pattern each build a two-way searcher first,
//! which reads the whole phrase twice; over the corpus that set-up was a
//! seventh of the time taken to load the cards. The methods of [`Text`]
//! give the same answers with no set-up: they look for the phrase's rarest
//! byte and compare the phrase where it is found.
//!
//! | `str` | `Text` |
//! |---|---|
//! | `contains` | `has` |
//! | `find` | `at` |
//! | `rfind` | `at_last` |
//! | `split_once` | `cut` |
//! | `rsplit_once` | `cut_last` |
//! | `replace` | `sub` |
//! | `replacen` | `sub_n` |
//!
//! A pattern that is a `char` or a closure has no set-up; leave those with
//! `str`'s methods.

/// How common each byte is in Oracle text: its place in the list of bytes
/// by falling frequency, counted over the rendered corpus. A byte that is
/// not in the list is rarer than any that is.
const COMMONNESS: [u8; 256] = {
    let order = b" etarnoicsulhdygf.pm{},bw1vT+k:W/2AEC'DSRx";
    let mut table = [0u8; 256];
    // From the last of the list, the least common on it, upwards.
    let mut i = order.len();
    let mut place = 0u8;
    while i > 0 {
        i -= 1;
        place += 1;
        table[order[i] as usize] = place;
    }
    table
};

/// Where in `needle` its byte least likely to be in a text is. The first
/// byte not on the list will do. `None` for an empty phrase.
fn rarest(needle: &[u8]) -> Option<(usize, u8)> {
    let mut offset = 0;
    let mut least = u8::MAX;
    for (i, b) in needle.iter().enumerate() {
        let c = COMMONNESS[*b as usize];
        if c < least {
            least = c;
            offset = i;
            if c == 0 {
                break;
            }
        }
    }
    Some((offset, *needle.get(offset)?))
}

/// Where `needle` first is in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let n = needle.len();
    if n > hay.len() {
        return None;
    }
    let Some((offset, rare)) = rarest(needle) else {
        // An empty phrase is at the start of any text.
        return Some(0);
    };
    // A match starting at `s` has its rare byte at `s + offset`.
    let last = hay.len() - n;
    let mut start = 0;
    while start <= last {
        let s = start + memchr::memchr(rare, &hay[start + offset..=last + offset])?;
        if hay[s..s + n] == *needle {
            return Some(s);
        }
        start = s + 1;
    }
    None
}

/// Where `needle` last is in `hay`.
fn find_last(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let n = needle.len();
    if n > hay.len() {
        return None;
    }
    let Some((offset, rare)) = rarest(needle) else {
        // An empty phrase is at the end of any text too.
        return Some(hay.len());
    };
    // The rare byte of a match starting at `s` is at `s + offset`; a
    // match starts no later than `end - 1`.
    let mut end = hay.len() - n + 1;
    while end > 0 {
        let s = memchr::memrchr(rare, &hay[offset..end + offset])?;
        if hay[s..s + n] == *needle {
            return Some(s);
        }
        end = s;
    }
    None
}

/// `str`'s searches for a phrase, without the set-up. See the module.
pub(crate) trait Text {
    /// `str::contains`.
    fn has(&self, phrase: &str) -> bool;
    /// `str::find`.
    fn at(&self, phrase: &str) -> Option<usize>;
    /// `str::rfind`.
    fn at_last(&self, phrase: &str) -> Option<usize>;
    /// `str::split_once`.
    fn cut<'a>(&'a self, phrase: &str) -> Option<(&'a str, &'a str)>;
    /// `str::rsplit_once`.
    fn cut_last<'a>(&'a self, phrase: &str) -> Option<(&'a str, &'a str)>;
    /// `str::replace`.
    fn sub(&self, phrase: &str, with: &str) -> String;
    /// `str::replacen`.
    fn sub_n(&self, phrase: &str, with: &str, count: usize) -> String;
}

impl Text for str {
    #[inline]
    fn has(&self, phrase: &str) -> bool {
        find(self.as_bytes(), phrase.as_bytes()).is_some()
    }

    #[inline]
    fn at(&self, phrase: &str) -> Option<usize> {
        find(self.as_bytes(), phrase.as_bytes())
    }

    #[inline]
    fn cut<'a>(&'a self, phrase: &str) -> Option<(&'a str, &'a str)> {
        let i = find(self.as_bytes(), phrase.as_bytes())?;
        // Both ends of a match of a whole phrase are character boundaries.
        Some((&self[..i], &self[i + phrase.len()..]))
    }

    #[inline]
    fn at_last(&self, phrase: &str) -> Option<usize> {
        find_last(self.as_bytes(), phrase.as_bytes())
    }

    #[inline]
    fn cut_last<'a>(&'a self, phrase: &str) -> Option<(&'a str, &'a str)> {
        let i = find_last(self.as_bytes(), phrase.as_bytes())?;
        Some((&self[..i], &self[i + phrase.len()..]))
    }

    #[inline]
    fn sub(&self, phrase: &str, with: &str) -> String {
        self.sub_n(phrase, with, usize::MAX)
    }

    fn sub_n(&self, phrase: &str, with: &str, count: usize) -> String {
        if phrase.is_empty() {
            // Between every two characters: `str`'s own rule.
            return self.replacen(phrase, with, count);
        }
        let Some(first) = find(self.as_bytes(), phrase.as_bytes()).filter(|_| count > 0) else {
            return self.to_owned();
        };
        let mut out = String::with_capacity(self.len() + with.len());
        let mut rest = self;
        let mut next = Some(first);
        let mut left = count;
        while let Some(i) = next {
            out.push_str(&rest[..i]);
            out.push_str(with);
            rest = &rest[i + phrase.len()..];
            left -= 1;
            next = if left == 0 {
                None
            } else {
                find(rest.as_bytes(), phrase.as_bytes())
            };
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Text;

    /// Every method agrees with `str`'s over phrases that are absent, at
    /// either end, repeated, overlapping themselves, empty, longer than the
    /// text, and not ASCII.
    #[test]
    fn agrees_with_str() {
        let texts = [
            "",
            "a",
            "aaa",
            "abcabcabc",
            "Whenever this creature attacks, draw a card.",
            "{T}: Add {G}. Activate only as a sorcery.",
            "Kicker {2}{G} \u{2014} Put a +1/+1 counter on it. \u{2022} one \u{2022} two",
            "x x  x   x",
            ".\" and \".\", \"",
        ];
        let phrases = [
            "",
            "a",
            "aa",
            "abc",
            "bca",
            "cab",
            "c",
            " ",
            "  ",
            "x ",
            " x",
            ". ",
            ".",
            "card.",
            "Whenever",
            "Whenever this creature attacks, draw a card.",
            "Whenever this creature attacks, draw a card. ",
            "{G}",
            "\u{2014}",
            "\u{2022} ",
            " \u{2022} two",
            ".\", \"",
            "Activate only",
            "zzz",
        ];
        for t in texts {
            for p in phrases {
                assert_eq!(t.has(p), t.contains(p), "{t:?} has {p:?}");
                assert_eq!(t.at(p), t.find(p), "{t:?} at {p:?}");
                assert_eq!(t.cut(p), t.split_once(p), "{t:?} cut {p:?}");
                assert_eq!(t.at_last(p), t.rfind(p), "{t:?} at_last {p:?}");
                assert_eq!(t.cut_last(p), t.rsplit_once(p), "{t:?} cut_last {p:?}");
                for with in ["", "Q", "abc", "a", "\u{2014}"] {
                    assert_eq!(t.sub(p, with), t.replace(p, with), "{t:?} sub {p:?}");
                    for n in 0..4 {
                        assert_eq!(
                            t.sub_n(p, with, n),
                            t.replacen(p, with, n),
                            "{t:?} sub_n {p:?} {n}"
                        );
                    }
                }
            }
        }
    }
}
