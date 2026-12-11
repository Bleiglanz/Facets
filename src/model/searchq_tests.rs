use super::*;

fn q(s: &str) -> Query {
    parse(s).unwrap_or_else(|| panic!("no query from {s:?}"))
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[test]
fn one_word_and_several_words() {
    assert_eq!(
        q("Bericht"),
        Query {
            text: "Bericht".into(),
            short: false
        }
    );
    // White space of any kind, at the ends and between words, is one space.
    assert_eq!(q("  quarterly \t\n report  ").text, "quarterly report");
    assert_eq!(q("a\u{a0}b\u{2003}c").text, "a b c");
    // Control characters separate words and never reach the database.
    assert_eq!(q("a\u{0}b\u{2}c\u{7f}").text, "a b c");
    assert_eq!(parse(""), None);
    assert_eq!(parse(" \t\u{0}\n"), None);
}

#[test]
fn short_inputs_are_marked() {
    assert!(q("a").short);
    assert!(q("ab").short);
    assert!(!q("abc").short);
    // Characters count, not bytes.
    assert!(q("öä").short);
    assert!(!q("öäü").short);
    // Two letters with a space between them are three characters.
    assert!(!q("a b").short);
}

#[test]
fn a_quoted_phrase_and_query_syntax_pass_unchanged() {
    // websearch_to_tsquery reads quotes, "or" and "-" itself and takes anything else as
    // text; nothing is escaped or removed here.
    for s in [
        "\"quarterly report\"",
        "\"unclosed phrase",
        "cats or dogs -birds",
        "a & b | !c",
        "(open <-> close):*",
        "50% _off\\",
        "'; drop table object; --",
        "<script>alert(1)</script>",
        "::: &&& ||| !!!",
    ] {
        assert_eq!(q(s).text, s, "{s}");
        assert!(!q(s).short);
    }
}

#[test]
fn a_very_long_input_is_cut() {
    let long = "wort ".repeat(10_000);
    let cut = q(&long);
    assert!(cut.text.chars().count() <= MAX_CHARS);
    assert!(cut.text.starts_with("wort wort"));
    assert!(!cut.text.ends_with(' '));
    // At a character, not inside one.
    let umlauts = "ä".repeat(MAX_CHARS + 50);
    assert_eq!(q(&umlauts).text.chars().count(), MAX_CHARS);
    assert_eq!(q(&"x".repeat(MAX_CHARS)).text.len(), MAX_CHARS);
}

#[test]
fn ticket_numbers_are_recognised() {
    assert_eq!(ticket_number("T-12"), Some(12));
    assert_eq!(ticket_number("t-7"), Some(7));
    assert_eq!(ticket_number("42"), Some(42));
    assert_eq!(ticket_number("T-"), None);
    assert_eq!(ticket_number("T-1x"), None);
    assert_eq!(ticket_number("12 monkeys"), None);
    assert_eq!(ticket_number("1234567890123"), None);
}

#[test]
fn the_kinds_a_search_covers() {
    let full = q("report");
    let short = q("re");
    assert_eq!(
        facets("", &full),
        (TITLE_FACETS.to_vec(), TEXT_FACETS.to_vec())
    );
    assert_eq!(facets("ticket", &full), (vec!["ticket"], vec!["ticket"]));
    assert_eq!(facets("channel", &full), (vec!["channel"], vec![]));
    // Messages have no title; they are searched apart.
    assert_eq!(facets("message", &full), (vec![], vec![]));
    assert!(with_messages("", &full) && with_messages("message", &full));
    assert!(!with_messages("document", &full));
    // A short input: titles only.
    assert_eq!(facets("", &short), (TITLE_FACETS.to_vec(), vec![]));
    assert_eq!(facets("document", &short), (vec!["document"], vec![]));
    assert!(!with_messages("", &short) && !with_messages("message", &short));
}

#[test]
fn titles_stand_before_text_and_nothing_is_listed_twice() {
    let titles = [(id(1), 4.9), (id(2), 2.3), (id(3), 1.1)];
    let text = [(id(9), 7.5), (id(2), 0.4), (id(8), 0.2)];
    let m = merge(None, &titles, &text, 50);
    let ids: Vec<Uuid> = m.iter().map(|m| m.id).collect();
    assert_eq!(ids, [id(1), id(2), id(3), id(9), id(8)]);
    // The title match whose text matched as well gets the excerpt.
    let excerpts: Vec<bool> = m.iter().map(|m| m.in_text).collect();
    assert_eq!(excerpts, [false, true, false, true, true]);
    // Every title score is above every text score, whatever the rank.
    let lowest_title = m[..3].iter().map(|m| m.score).fold(f32::MAX, f32::min);
    let highest_text = m[3..].iter().map(|m| m.score).fold(f32::MIN, f32::max);
    assert!(lowest_title > highest_text, "{lowest_title} {highest_text}");
    // The scores fall along the list.
    assert!(m.windows(2).all(|w| w[0].score >= w[1].score), "{m:?}");

    // At most `limit`, titles first.
    let m = merge(None, &titles, &text, 4);
    assert_eq!(m.len(), 4);
    assert_eq!(m[3].id, id(9));
    assert!(merge(None, &[], &[], 50).is_empty());
    assert!(merge(None, &titles, &text, 0).is_empty());
}

#[test]
fn a_ticket_found_by_its_number_stands_first() {
    let titles = [(id(1), 5.0), (id(7), 2.0)];
    let text = [(id(7), 0.3)];
    let m = merge(Some(id(7)), &titles, &text, 50);
    assert_eq!(m.iter().map(|m| m.id).collect::<Vec<_>>(), [id(7), id(1)]);
    assert_eq!(m[0].score, NUMBER_SCORE);
    assert!(m[0].in_text);
    assert!(m[0].score > m[1].score);
    let m = merge(Some(id(5)), &[], &[], 50);
    assert_eq!((m.len(), m[0].in_text), (1, false));
}

#[test]
fn text_scores_stay_below_titles() {
    assert_eq!(text_score(0.25), 0.25);
    assert_eq!(text_score(-1.0), 0.0);
    assert!(text_score(12.0) < TITLE_BASE);
    assert!(text_score(f32::INFINITY) < TITLE_BASE);
    assert_eq!(text_score(f32::NAN), 0.0);
    // A title score is never negative under its base.
    let m = merge(None, &[(id(1), -3.0)], &[], 5);
    assert_eq!(m[0].score, TITLE_BASE);
}
