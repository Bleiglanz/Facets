//! Search timing (implementation4.md, item 1): with 50,000 generated documents a palette
//! query answers in under 100 ms at the 95th percentile on the development machine.
//!
//! Generating the documents takes several minutes, so the test is not part of the normal
//! run: `cargo test --test search_perf -- --ignored --nocapture` prints the measured values.

mod common;

use common::*;
use std::time::{Duration, Instant};

const DOCUMENTS: i32 = 50_000;
const LIMIT: Duration = Duration::from_millis(100);

#[tokio::test]
#[ignore = "generates 50,000 documents; run it on its own"]
async fn a_palette_query_over_fifty_thousand_documents_answers_within_100_ms() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;

    // Documents through the application's own function, as the master: titles of two or
    // three words and texts of sixty, from a vocabulary of 4,000 made-up words in which a
    // few are frequent and most are rare, as in real text. One in fifty is restricted.
    let started = Instant::now();
    let mut tx = facets::db::begin_as(&app.pool, facets::auth::SYSTEM)
        .await
        .unwrap();
    let generate = "do $$
         declare
           syll text[] := array['ber','icht','rech','nung','plan','ung','ver','trag','kun','de',
             'lie','fer','pro','jekt','an','ge','bot','haus','halt','zeit','mit','ar','beit',
             're','port','meet','ing','in','voice','cus','tom','er','sched','ule','bud','get',
             'road','map','stra','te','gy','ana','ly','sis','de','sign','mark','et','lauf','werk'];
           words text[];
           home uuid := (select object_id from core_ref where name = 'home');
           t text; b text; id uuid; n int := array_length(syll, 1);
         begin
           select array_agg(syll[1 + (i * 7) % n] || syll[1 + (i * 13 + i / n) % n]
                            || case when i % 3 = 0 then syll[1 + (i * 29 + i / 7) % n] else '' end)
             into words from generate_series(1, 4000) i;
           for i in 1..$N loop
             -- Squaring a random number makes the first words frequent and the last rare.
             t := initcap(words[1 + floor(random() ^ 2 * 3999)::int]) || ' '
               || words[1 + floor(random() ^ 2 * 3999)::int]
               || case when i % 2 = 0 then ' ' || words[1 + floor(random() * 3999)::int] else '' end;
             select string_agg(words[1 + floor(random() ^ 2 * 3999)::int], ' ')
               into b from generate_series(1, 60);
             id := document_create(home, t, b);
             if i % 50 = 0 then
               perform acl_override(id);
               perform acl_set_inherits(id, false);
             end if;
           end loop;
         end $$"
        .replace("$N", &DOCUMENTS.to_string());
    sqlx::query(sqlx::AssertSqlSafe(generate))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut owner = app.owner().await;
    sqlx::query("analyze").execute(&mut owner).await.unwrap();
    eprintln!(
        "{DOCUMENTS} documents generated in {:.0?}",
        started.elapsed()
    );

    // What people type into the palette: the start of a title, a word, a word with a typing
    // error, two words, a phrase, a rare and a frequent word, two letters, nothing found.
    let sample: Vec<(String, String)> = sqlx::query_as(
        "select title, body from document where title <> 'Welcome' order by object_id limit 400",
    )
    .fetch_all(&mut owner)
    .await
    .unwrap();
    let mut queries: Vec<String> = Vec::new();
    for (i, (title, body)) in sample.iter().enumerate() {
        let first = title.split(' ').next().unwrap();
        let words: Vec<&str> = body.split(' ').collect();
        let q = match i % 8 {
            0 => first.chars().take(4).collect(),
            1 => first.to_string(),
            2 => {
                // One wrong letter in the middle of the word.
                let mut c: Vec<char> = first.chars().collect();
                let at = c.len() / 2;
                c[at] = if c[at] == 'x' { 'y' } else { 'x' };
                c.into_iter().collect()
            }
            3 => format!("{} {}", words[3], words[17]),
            4 => format!("\"{} {}\"", words[10], words[11]),
            5 => words[i % words.len()].to_string(),
            6 => first.chars().take(2).collect(),
            _ => title.clone(),
        };
        queries.push(q);
    }
    queries.push("zzzzqqqq".into());

    let mut times: Vec<(Duration, &str)> = Vec::new();
    let mut found = 0;
    // Once through without measuring: connections, plans and caches are warm for people too.
    for pass in 0..2 {
        for q in &queries {
            let at = Instant::now();
            let r = ada
                .get(app.url("/ui/palette"))
                .query(&[("q", q.as_str())])
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200, "{q}");
            let html = r.text().await.unwrap();
            if pass == 1 {
                times.push((at.elapsed(), q));
                found += usize::from(html.contains("palette-opt-"));
            }
        }
    }
    times.sort();
    let at = |p: f64| times[((times.len() as f64 * p).ceil() as usize).min(times.len()) - 1];
    let (p50, p95, p99, max) = (at(0.50), at(0.95), at(0.99), times[times.len() - 1]);
    eprintln!(
        "palette over {DOCUMENTS} documents, {} queries ({found} with results): \
         p50 {:.1?}, p95 {:.1?} ({:?}), p99 {:.1?}, slowest {:.1?} ({:?})",
        times.len(),
        p50.0,
        p95.0,
        p95.1,
        p99.0,
        max.0,
        max.1
    );
    assert!(
        found > times.len() / 2,
        "most queries should find something"
    );
    assert!(p95.0 < LIMIT, "p95 {:?} is not under {LIMIT:?}", p95.0);
    app.stop().await;
}
