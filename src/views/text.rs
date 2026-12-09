//! Small pieces of text the pages are made of: counts with their noun, times relative to
//! now, ticket numbers, initials and the colour of an avatar. The clock is an argument.

use time::OffsetDateTime;
use uuid::Uuid;

/// A stable colour index (0..8) derived from an id; `web/app.ts` computes the same.
pub fn color_index(id: Uuid) -> u8 {
    (id.as_bytes().iter().map(|b| *b as u32).sum::<u32>() % 8) as u8
}

pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
        .filter(|p| !p.is_empty())
        .collect();
    let s: String = match parts.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    s.to_uppercase()
}

/// "2 minutes ago", "yesterday", "12 Mar 2026".
pub fn relative_time_at(t: OffsetDateTime, now: OffsetDateTime) -> String {
    let secs = (now - t).whole_seconds();
    if secs < 45 {
        return "just now".into();
    }
    let mins = secs / 60;
    if mins < 60 {
        return if mins <= 1 {
            "1 minute ago".into()
        } else {
            format!("{mins} minutes ago")
        };
    }
    let hours = mins / 60;
    if hours < 24 {
        return if hours == 1 {
            "1 hour ago".into()
        } else {
            format!("{hours} hours ago")
        };
    }
    let days = hours / 24;
    if days == 1 {
        return "yesterday".into();
    }
    if days < 7 {
        return format!("{days} days ago");
    }
    absolute_date(t)
}

pub fn absolute_date(t: OffsetDateTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {} {}",
        t.day(),
        MONTHS[t.month() as usize - 1],
        t.year()
    )
}

pub fn iso(t: OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// A count with its noun: "1 column", "2 columns".
pub fn count_label(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// "T-123"
pub fn ticket_number(n: i64) -> String {
    format!("T-{n}")
}

/// A title as shown: an empty one is "Untitled".
pub fn display_title(t: &str) -> &str {
    if t.trim().is_empty() { "Untitled" } else { t }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
