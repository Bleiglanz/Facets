//! Search, the part without a database: the input as it is searched, which kinds of
//! object a search covers, and how title matches and text matches become one list.

use uuid::Uuid;

/// Inputs are cut to this many characters; nobody types more on purpose.
pub const MAX_CHARS: usize = 200;
/// From this length on, titles are matched anywhere and by similarity, and text is
/// searched. Shorter inputs match the start of a title only.
pub const MIN_FULL: usize = 3;

/// The kinds found by their title, and those found by their text (messages have no title
/// and are searched apart).
pub const TITLE_FACETS: [&str; 6] = [
    "space",
    "document",
    "datatable",
    "channel",
    "ticket",
    "file",
];
pub const TEXT_FACETS: [&str; 2] = ["document", "ticket"];

/// An input, ready for the database. The text is given to `websearch_to_tsquery` and to
/// the title match as it is: both take any characters, so nothing is escaped here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// Trimmed, without control characters, runs of white space as one space, cut to
    /// [`MAX_CHARS`].
    pub text: String,
    /// Fewer than [`MIN_FULL`] characters: the start of titles only.
    pub short: bool,
}

/// The input as it is searched; `None` when nothing is left of it.
pub fn parse(input: &str) -> Option<Query> {
    let mut text = String::new();
    for word in input
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
    {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
    }
    if text.chars().count() > MAX_CHARS {
        text = text.chars().take(MAX_CHARS).collect::<String>();
        text.truncate(text.trim_end().len());
    }
    if text.is_empty() {
        return None;
    }
    let short = text.chars().count() < MIN_FULL;
    Some(Query { text, short })
}

/// "T-12", "t-12" or "12": a ticket number.
pub fn ticket_number(q: &str) -> Option<i64> {
    let digits = q
        .strip_prefix("T-")
        .or_else(|| q.strip_prefix("t-"))
        .unwrap_or(q);
    if digits.is_empty() || digits.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Which facets a search of `kind` (empty: everything) finds by title and by text.
pub fn facets(kind: &str, q: &Query) -> (Vec<&'static str>, Vec<&'static str>) {
    let pick = |all: &[&'static str]| -> Vec<&'static str> {
        all.iter()
            .copied()
            .filter(|f| kind.is_empty() || *f == kind)
            .collect()
    };
    let text = if q.short {
        Vec::new()
    } else {
        pick(&TEXT_FACETS)
    };
    (pick(&TITLE_FACETS), text)
}

/// Whether messages are searched: by their text only, so not for a short input.
pub fn with_messages(kind: &str, q: &Query) -> bool {
    !q.short && (kind.is_empty() || kind == "message")
}

/// A match: the object, its score, and whether its text matched (it then gets an excerpt).
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: Uuid,
    pub score: f32,
    pub in_text: bool,
}

/// Scores of title matches start here, so that every one of them stands above every text
/// match.
pub const TITLE_BASE: f32 = 1.0;
/// A ticket found by its number stands first.
pub const NUMBER_SCORE: f32 = 7.0;

/// A text rank as a score below every title match.
pub fn text_score(rank: f32) -> f32 {
    if rank.is_nan() {
        return 0.0;
    }
    rank.clamp(0.0, TITLE_BASE - 0.01)
}

/// One list of at most `limit`: the ticket of that number, the title matches in their
/// order, then the text matches in theirs. An object is listed once; when its title and
/// its text both match it keeps the place of the title and gets the excerpt.
pub fn merge(
    number: Option<Uuid>,
    titles: &[(Uuid, f32)],
    text: &[(Uuid, f32)],
    limit: usize,
) -> Vec<Match> {
    let in_text = |id: Uuid| text.iter().any(|t| t.0 == id);
    let mut out: Vec<Match> = Vec::new();
    if let Some(id) = number {
        out.push(Match {
            id,
            score: NUMBER_SCORE,
            in_text: in_text(id),
        });
    }
    for &(id, score) in titles {
        if out.iter().all(|m| m.id != id) {
            out.push(Match {
                id,
                score: TITLE_BASE + score.max(0.0),
                in_text: in_text(id),
            });
        }
    }
    for &(id, rank) in text {
        if out.iter().all(|m| m.id != id) {
            out.push(Match {
                id,
                score: text_score(rank),
                in_text: true,
            });
        }
    }
    out.truncate(limit);
    out
}

#[cfg(test)]
#[path = "searchq_tests.rs"]
mod tests;
