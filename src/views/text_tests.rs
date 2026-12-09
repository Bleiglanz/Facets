//! Unit tests of `text`.

use super::*;
use time::Duration;
use time::macros::datetime;

#[test]
fn singular_and_plural() {
    for (n, one, want) in [
        (0, "column", "0 columns"),
        (1, "column", "1 column"),
        (2, "column", "2 columns"),
        (11, "row", "11 rows"),
        (21, "row", "21 rows"),
        (1, "ticket", "1 ticket"),
        (1000, "file", "1000 files"),
    ] {
        assert_eq!(count_label(n, one), want);
    }
}

#[test]
fn relative_time_against_a_given_clock() {
    let now = datetime!(2026-03-12 12:00:00 UTC);
    let cases = [
        (Duration::seconds(0), "just now"),
        (Duration::seconds(44), "just now"),
        (Duration::seconds(45), "1 minute ago"),
        (Duration::seconds(119), "1 minute ago"),
        (Duration::seconds(120), "2 minutes ago"),
        (Duration::minutes(5), "5 minutes ago"),
        (Duration::minutes(59), "59 minutes ago"),
        (Duration::minutes(60), "1 hour ago"),
        (Duration::minutes(119), "1 hour ago"),
        (Duration::hours(2), "2 hours ago"),
        (Duration::hours(23), "23 hours ago"),
        (Duration::hours(24), "yesterday"),
        (Duration::hours(47), "yesterday"),
        (Duration::hours(48), "2 days ago"),
        (Duration::days(6), "6 days ago"),
        // From a week on: the date.
        (Duration::days(7), "5 Mar 2026"),
        (Duration::days(71), "31 Dec 2025"),
        (Duration::days(800), "2 Jan 2024"),
        // A time in the future (clocks differ): not "in -3 minutes".
        (Duration::seconds(-30), "just now"),
        (Duration::hours(-5), "just now"),
    ];
    for (ago, want) in cases {
        assert_eq!(relative_time_at(now - ago, now), want, "{ago}");
    }
    // The same instant in another offset reads the same.
    assert_eq!(
        relative_time_at(datetime!(2026-03-12 13:55:00 +2), now),
        "5 minutes ago"
    );
    // The wall-clock wrapper uses the machine's clock.
    assert_eq!(
        crate::views::relative_time(time::OffsetDateTime::now_utc()),
        "just now"
    );
    assert_eq!(
        crate::views::relative_time(time::OffsetDateTime::now_utc() - Duration::minutes(5)),
        "5 minutes ago"
    );
}

#[test]
fn dates_in_full() {
    for (t, date, stamp) in [
        (
            datetime!(2026-03-12 09:05:07 UTC),
            "12 Mar 2026",
            "2026-03-12T09:05:07Z",
        ),
        (
            datetime!(2026-01-01 00:00:00 UTC),
            "1 Jan 2026",
            "2026-01-01T00:00:00Z",
        ),
        (
            datetime!(2024-02-29 23:59:59 UTC),
            "29 Feb 2024",
            "2024-02-29T23:59:59Z",
        ),
        (
            datetime!(2025-12-31 23:30:00 -5),
            "31 Dec 2025",
            "2025-12-31T23:30:00-05:00",
        ),
    ] {
        assert_eq!(absolute_date(t), date);
        assert_eq!(iso(t), stamp);
    }
    let months: Vec<String> = (1..=12u8)
        .map(|m| {
            absolute_date(
                datetime!(2026-01-15 0:00 UTC)
                    .replace_month(time::Month::try_from(m).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        months.join(","),
        "15 Jan 2026,15 Feb 2026,15 Mar 2026,15 Apr 2026,15 May 2026,15 Jun 2026,15 Jul 2026,15 Aug 2026,15 Sep 2026,15 Oct 2026,15 Nov 2026,15 Dec 2026"
    );
}

#[test]
fn ticket_numbers_and_titles() {
    for (n, want) in [
        (1, "T-1"),
        (123, "T-123"),
        (100_000, "T-100000"),
        (0, "T-0"),
    ] {
        assert_eq!(ticket_number(n), want);
        assert_eq!(crate::views::tickets::number(n), want);
    }
    for (t, want) in [
        ("Roadmap", "Roadmap"),
        ("", "Untitled"),
        ("   ", "Untitled"),
        ("\t\n", "Untitled"),
        (" x ", " x "),
    ] {
        assert_eq!(display_title(t), want);
    }
}

#[test]
fn initials_of_a_name() {
    for (name, want) in [
        ("ada", "AD"),
        ("Ada Lovelace", "AL"),
        ("ada lovelace", "AL"),
        ("Ada Augusta Lovelace", "AL"),
        ("bob.example.x", "BX"),
        ("first_last", "FL"),
        ("jean-luc", "JL"),
        ("  spaced   out  ", "SO"),
        ("x", "X"),
        ("", "?"),
        (" .-_ ", "?"),
        ("émile zola", "ÉZ"),
        ("李 小龙", "李小"),
        ("ß", "SS"),
    ] {
        assert_eq!(initials(name), want, "{name:?}");
    }
}

#[test]
fn the_colour_of_an_id_is_stable_and_one_of_eight() {
    assert_eq!(color_index(Uuid::nil()), 0);
    assert_eq!(color_index(Uuid::from_u128(1)), 1);
    assert_eq!(color_index(Uuid::from_u128(8)), 0);
    assert_eq!(color_index(Uuid::from_u128(0x0100)), 1);
    assert_eq!(
        color_index(Uuid::from_u128(u128::MAX)),
        ((16 * 255) % 8) as u8
    );
    let id: Uuid = "018f3b2a-7c4d-7e11-9a55-0123456789ab".parse().unwrap();
    let first = color_index(id);
    for _ in 0..10 {
        // The same id, the same colour, also for a copy parsed again from its text.
        assert_eq!(color_index(id.to_string().parse().unwrap()), first);
    }
    // Every id lands in 0..8, and all eight are used.
    let mut seen = [false; 8];
    for n in 0..500u128 {
        let c = color_index(Uuid::from_u128(n * 0x0101_0301));
        assert!(c < 8);
        seen[c as usize] = true;
    }
    assert_eq!(seen, [true; 8]);
}
