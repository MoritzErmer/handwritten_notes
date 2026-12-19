//! Searching recognized handwriting and typed text, and putting recognized words back together into lines.

// Imports
use p2d::bounding_volume::{Aabb, BoundingVolume};

/// A word that the handwriting recognition read.
#[derive(Debug, Clone, PartialEq)]
pub struct RecognizedWord {
    /// The most likely reading.
    pub text: String,
    /// Other readings the recognition considers possible.
    pub alternatives: Vec<String>,
    /// Where the word is written, in document coordinates.
    pub bounds: Aabb,
}

/// What the search looks through on one page.
#[derive(Debug, Clone, Default)]
pub struct SearchPage<'a> {
    pub page: usize,
    /// The recognized handwriting, in reading order.
    pub words: &'a [RecognizedWord],
    /// Typed text fields: their text and bounds.
    pub texts: Vec<(&'a str, Aabb)>,
}

/// A place where the search text was found.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub page: usize,
    pub bounds: Aabb,
    /// Some text before the hit, for showing it in a list.
    pub before: String,
    /// The text that matched.
    pub matched: String,
    /// Some text after the hit.
    pub after: String,
    /// Whether the hit is in handwriting (or else in a typed text field).
    pub handwritten: bool,
}

/// How many words or characters of context are shown around a hit.
const CONTEXT_WORDS: usize = 4;
const CONTEXT_CHARS: usize = 30;

/// Lowercase, umlauts and ß folded, so that "Strasse" finds "Straße" and "Ubung" finds "Übung".
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            'é' | 'è' | 'ê' => out.push('e'),
            'á' | 'à' | 'â' => out.push('a'),
            c => out.push(c),
        }
    }
    out
}

/// Strip punctuation around a word.
fn trim_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

fn levenshtein_at_most_one(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

/// Whether a handwritten word matches one word of the search.
///
/// Every reading of the word counts. Longer search words also match with one wrong letter, because the
/// recognition sometimes misreads a letter.
fn word_matches(word: &RecognizedWord, token: &str) -> bool {
    std::iter::once(&word.text)
        .chain(word.alternatives.iter())
        .any(|candidate| {
            let candidate = normalize(trim_word(candidate));
            if candidate.is_empty() {
                return false;
            }
            candidate.contains(token)
                || (token.chars().count() >= 5 && levenshtein_at_most_one(&candidate, token))
        })
}

fn join_words(words: &[RecognizedWord]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn merge_bounds(words: &[RecognizedWord]) -> Option<Aabb> {
    words.iter().map(|w| w.bounds).reduce(|a, b| a.merged(&b))
}

/// Find the search text in the pages. The hits come in page order, handwriting before typed text.
pub fn search(pages: &[SearchPage<'_>], query: &str) -> Vec<SearchHit> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| normalize(trim_word(t)))
        .filter(|t| !t.is_empty())
        .collect();
    let mut hits = vec![];
    if tokens.is_empty() {
        return hits;
    }
    for page in pages {
        let words = page.words;
        let mut i = 0;
        while i + tokens.len() <= words.len() {
            let matched = tokens
                .iter()
                .enumerate()
                .all(|(j, token)| word_matches(&words[i + j], token));
            if !matched {
                i += 1;
                continue;
            }
            let end = i + tokens.len();
            let Some(bounds) = merge_bounds(&words[i..end]) else {
                i += 1;
                continue;
            };
            hits.push(SearchHit {
                page: page.page,
                bounds,
                before: join_words(&words[i.saturating_sub(CONTEXT_WORDS)..i]),
                matched: join_words(&words[i..end]),
                after: join_words(&words[end..(end + CONTEXT_WORDS).min(words.len())]),
                handwritten: true,
            });
            i = end;
        }

        let needle: Vec<char> = normalize(&tokens.join(" ")).chars().collect();
        for (text, bounds) in &page.texts {
            let chars: Vec<char> = text.chars().collect();
            // The folded text with runs of whitespace collapsed, and where each folded char came from.
            let mut folded: Vec<char> = vec![];
            let mut origin: Vec<usize> = vec![];
            for (i, c) in chars.iter().enumerate() {
                if c.is_whitespace() {
                    if folded.last().is_some_and(|l| *l != ' ') {
                        folded.push(' ');
                        origin.push(i);
                    }
                    continue;
                }
                for f in normalize(&c.to_string()).chars() {
                    folded.push(f);
                    origin.push(i);
                }
            }
            let mut start = 0;
            while start + needle.len() <= folded.len() {
                if folded[start..start + needle.len()] != needle[..] {
                    start += 1;
                    continue;
                }
                let (from, to) = (origin[start], origin[start + needle.len() - 1] + 1);
                let collapse = |s: &[char]| {
                    s.iter()
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                hits.push(SearchHit {
                    page: page.page,
                    bounds: *bounds,
                    before: collapse(&chars[from.saturating_sub(CONTEXT_CHARS)..from]),
                    matched: chars[from..to].iter().collect(),
                    after: collapse(&chars[to..(to + CONTEXT_CHARS).min(chars.len())]),
                    handwritten: false,
                });
                start += needle.len();
            }
        }
    }
    hits
}

/// Put recognized words back together as lines of text, sorted top to bottom and left to right.
///
/// Returns the text and the typical height of a line.
pub fn words_to_text(words: &[RecognizedWord]) -> (String, Option<f64>) {
    let mut sorted: Vec<&RecognizedWord> =
        words.iter().filter(|w| !w.text.trim().is_empty()).collect();
    if sorted.is_empty() {
        return (String::new(), None);
    }
    sorted.sort_by(|a, b| a.bounds.center()[1].total_cmp(&b.bounds.center()[1]));

    let mut lines: Vec<(f64, f64, Vec<&RecognizedWord>)> = vec![];
    for word in sorted {
        let (top, bottom) = (word.bounds.mins[1], word.bounds.maxs[1]);
        let height = (bottom - top).max(1e-6);
        let line = lines.iter_mut().find(|(line_top, line_bottom, _)| {
            let overlap = bottom.min(*line_bottom) - top.max(*line_top);
            let line_height = (*line_bottom - *line_top).max(1e-6);
            overlap >= height.min(line_height) * 0.4
        });
        match line {
            Some((line_top, line_bottom, members)) => {
                *line_top = line_top.min(top);
                *line_bottom = line_bottom.max(bottom);
                members.push(word);
            }
            None => lines.push((top, bottom, vec![word])),
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut heights: Vec<f64> = words.iter().map(|w| w.bounds.extents()[1]).collect();
    heights.sort_by(|a, b| a.total_cmp(b));
    let line_height = heights.get(heights.len() / 2).copied();

    let text = lines
        .into_iter()
        .map(|(_, _, mut members)| {
            members.sort_by(|a, b| a.bounds.mins[0].total_cmp(&b.bounds.mins[0]));
            members
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n");
    (text, line_height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2d::math::Vector2;

    fn word(text: &str, alternatives: &[&str], x: f64, y: f64) -> RecognizedWord {
        RecognizedWord {
            text: text.to_string(),
            alternatives: alternatives.iter().map(|a| a.to_string()).collect(),
            bounds: Aabb::new(Vector2::new(x, y), Vector2::new(x + 50.0, y + 20.0)),
        }
    }

    #[test]
    fn finds_word_case_and_umlaut_insensitive() {
        let words = vec![
            word("Heute", &[], 0.0, 0.0),
            word("Übung", &[], 60.0, 0.0),
            word("Mathe.", &[], 120.0, 0.0),
        ];
        let pages = [SearchPage {
            page: 2,
            words: &words,
            texts: vec![],
        }];
        let hits = search(&pages, "ubung");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 2);
        assert_eq!(hits[0].matched, "Übung");
        assert_eq!(hits[0].before, "Heute");
        assert_eq!(hits[0].after, "Mathe.");
        assert!(hits[0].handwritten);
        assert_eq!(search(&pages, "mathe").len(), 1);
        assert_eq!(search(&pages, "  ").len(), 0);
    }

    #[test]
    fn uses_alternative_readings_and_tolerates_one_letter() {
        let words = vec![
            word("Klavsur", &["Klausur"], 0.0, 0.0),
            word("Integrsl", &[], 60.0, 0.0),
        ];
        let pages = [SearchPage {
            page: 0,
            words: &words,
            texts: vec![],
        }];
        assert_eq!(search(&pages, "Klausur").len(), 1);
        assert_eq!(search(&pages, "Integral").len(), 1);
        // short words need to match exactly
        assert_eq!(search(&pages, "Kla").len(), 1);
        assert_eq!(search(&pages, "Klo").len(), 0);
    }

    #[test]
    fn finds_phrases_over_several_words() {
        let words = vec![
            word("die", &[], 0.0, 0.0),
            word("partielle", &[], 60.0, 0.0),
            word("Integration", &[], 120.0, 0.0),
        ];
        let pages = [SearchPage {
            page: 0,
            words: &words,
            texts: vec![],
        }];
        let hits = search(&pages, "partielle integration");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].bounds.mins[0], 60.0);
        assert_eq!(hits[0].bounds.maxs[0], 170.0);
        assert_eq!(search(&pages, "die integration").len(), 0);
    }

    #[test]
    fn finds_typed_text() {
        let bounds = Aabb::new(Vector2::new(0.0, 0.0), Vector2::new(10.0, 10.0));
        let pages = [SearchPage {
            page: 1,
            words: &[],
            texts: vec![("Die Straße ist lang. Straße!", bounds)],
        }];
        let hits = search(&pages, "strasse");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].matched, "Straße");
        assert_eq!(hits[0].before, "Die");
        assert!(!hits[0].handwritten);
        assert_eq!(search(&pages, "ist   lang")[0].matched, "ist lang");
    }

    #[test]
    fn words_become_lines() {
        let words = vec![
            word("Welt", &[], 60.0, 2.0),
            word("Zeile", &[], 0.0, 40.0),
            word("Hallo", &[], 0.0, 0.0),
            word("zwei", &[], 60.0, 41.0),
        ];
        let (text, line_height) = words_to_text(&words);
        assert_eq!(text, "Hallo Welt\nZeile zwei");
        assert_eq!(line_height, Some(20.0));
        assert_eq!(words_to_text(&[]).0, "");
    }
}
