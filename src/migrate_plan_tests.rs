//! Unit tests of `migrate_plan`.

use super::*;

#[test]
fn what_is_a_migration() {
    for yes in [
        "01_core.sql",
        "04_app.sql",
        "05_part2_model.sql",
        "08_x.sql",
        "0.sql",
        "8.sql",
        "10_later.sql",
        "8a.sql",
    ] {
        assert!(is_migration(yes), "{yes}");
    }
    // The smoke test, notes, backups, and anything that does not start with 0 to 8.
    for no in [
        "99_smoke.sql",
        "9_x.sql",
        "README.md",
        "01_core.sql.bak",
        "01_core.SQL",
        "x01_core.sql",
        "_01.sql",
        ".sql",
        "",
        "01_core",
        "sql",
        "٠1_core.sql",
    ] {
        assert!(!is_migration(no), "{no:?}");
    }
}

#[test]
fn migrations_run_in_name_order() {
    // As a directory listing gives them: in any order, with other files in between.
    let listing = [
        "07_part2_app.sql",
        "99_smoke.sql",
        "02_seed.sql",
        "README.md",
        "04_app.sql",
        "01_core.sql",
        "06_part2_functions.sql",
        "03_milestone1.sql",
        "05_part2_model.sql",
    ];
    assert_eq!(
        ordered(&listing),
        [
            "01_core.sql",
            "02_seed.sql",
            "03_milestone1.sql",
            "04_app.sql",
            "05_part2_model.sql",
            "06_part2_functions.sql",
            "07_part2_app.sql"
        ]
    );
    // The order is that of the names as text: two digits keep ten files in line.
    assert_eq!(
        ordered(&["10_b.sql", "2_a.sql", "09_c.sql", "1_d.sql"]),
        ["09_c.sql", "10_b.sql", "1_d.sql", "2_a.sql"]
    );
    assert_eq!(
        ordered(&["05_b.sql", "05_a.sql", "05_a.sql"]),
        ["05_a.sql", "05_b.sql"]
    );
    assert!(ordered::<&str>(&[]).is_empty());
    assert!(ordered(&["99_smoke.sql", "notes.txt"]).is_empty());
    // The files embedded in this binary are in that order, and they are the files of sql/.
    let embedded: Vec<&str> = crate::migrate::files().iter().map(|(n, _)| *n).collect();
    assert_eq!(ordered(&embedded), embedded);
    assert!(
        embedded.len() >= 3 && embedded[..3] == ["01_core.sql", "02_facets.sql", "03_seed.sql"]
    );
    assert!(!embedded.contains(&"99_smoke.sql"));
    assert!(
        crate::migrate::files()
            .iter()
            .all(|(_, sql)| !sql.trim().is_empty())
    );
}

#[test]
fn applied_files_are_skipped() {
    let files = [
        "01_core.sql",
        "02_seed.sql",
        "03_milestone1.sql",
        "04_app.sql",
    ];
    let none: [&str; 0] = [];
    let cases: [(&[&str], &[&str]); 7] = [
        // A fresh database: everything, in order.
        (&none, &files),
        // Up to date: nothing.
        (&files, &none),
        // The usual case: the new files at the end.
        (
            &["01_core.sql", "02_seed.sql"],
            &["03_milestone1.sql", "04_app.sql"],
        ),
        // The record's own order does not matter.
        (
            &["02_seed.sql", "01_core.sql", "04_app.sql"],
            &["03_milestone1.sql"],
        ),
        // A gap is filled; what follows it is not applied again.
        (
            &["01_core.sql", "03_milestone1.sql", "04_app.sql"],
            &["02_seed.sql"],
        ),
        // A recorded name that is no file any more is ignored.
        (
            &["01_core.sql", "00_removed.sql", "99_smoke.sql"],
            &["02_seed.sql", "03_milestone1.sql", "04_app.sql"],
        ),
        // Names are compared exactly.
        (&["01_CORE.sql", "01_core.sql ", "1_core.sql"], &files),
    ];
    for (done, want) in cases {
        assert_eq!(pending(&files, done), want, "{done:?}");
    }
    assert!(pending::<&str>(&[], &["01_core.sql"]).is_empty());
    // Owned names, as read from the database.
    let done: Vec<String> = vec!["01_core.sql".into()];
    assert_eq!(pending(&files, &done), &files[1..]);
    // Applying what is pending and asking again leaves nothing.
    let mut record: Vec<String> = done;
    record.extend(
        pending(&files, &record.clone())
            .iter()
            .map(|s| s.to_string()),
    );
    assert!(pending(&files, &record).is_empty());
}

#[test]
fn a_database_of_another_schema_is_recognised() {
    let v2 = [
        "01_core.sql",
        "02_facets.sql",
        "03_seed.sql",
        "04_search.sql",
    ];
    let none: [&str; 0] = [];
    // Fresh, partly applied and up to date: nothing foreign.
    assert!(foreign(&v2, &none).is_empty());
    assert!(foreign(&v2, &["01_core.sql", "02_facets.sql"]).is_empty());
    assert!(foreign(&v2, &v2).is_empty());
    // The first schema recorded files this one does not have, under names that partly
    // coincide: applying the rest on top would wreck it.
    let v1 = [
        "01_core.sql",
        "02_seed.sql",
        "03_milestone1.sql",
        "04_app.sql",
        "07_part2_app.sql",
        "02_seed.sql",
    ];
    assert_eq!(
        foreign(&v2, &v1),
        [
            "02_seed.sql",
            "03_milestone1.sql",
            "04_app.sql",
            "07_part2_app.sql"
        ]
    );
    // A newer build's database, seen by an older build.
    assert_eq!(foreign(&v2[..3], &v2), ["04_search.sql"]);
    // What is no migration by its name does not count.
    assert!(foreign(&v2, &["99_smoke.sql", "notes.txt"]).is_empty());
    let message = foreign_message(&foreign(&v2, &v1));
    assert!(message.contains("02_seed.sql, 03_milestone1.sql") && message.contains("no upgrade"));
}
