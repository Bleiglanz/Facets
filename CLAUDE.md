# CLAUDE.md

# Facets

A self-hosted team workspace: spaces, collaboratively edited documents and database-style
tables on one data model. Rust (Axum, maud, htmx, sqlx) on PostgreSQL 18, with two browser
islands: Tiptap for rich text and Tabulator for the grid.

**`implementation.md`, `implementation2.md` and `implementation3.md` are the specification.
Read all three completely, and read every file in `sql/`, before writing code.** This file holds only the rules that apply at all times.

## The database is the foundation

- Schema v2 is the baseline as of 2026-12-11. `sql/01_core.sql`, `sql/02_facets.sql`
  and `sql/03_seed.sql` are never edited again. Database changes go into new files from
  `sql/04_…` on, each with checks in `sql/99_smoke.sql`.
- Permissions are enforced in the database by row level security. Never re-implement a rights
  check in Rust as the only guard, and never work around RLS (no owner connection at run
  time, no `security definer` shortcuts added for convenience).
- The application connects as `facets_app`. Every request runs in one transaction that starts
  with `select set_config('app.principal', $1, true)`.
- Structural changes go through the SQL functions (create, move, delete, restore, share,
  columns, state, rich-text save). The application role cannot write `object` and must not
  try to.
- RLS hides rows silently and does not hide deleted objects: an empty result means "not
  found or not allowed" (answer 404), and every listing filters `deleted_at is null`.
- Identifiers in dynamic SQL come only from the catalog (`facet_def.pg_table`,
  `column_def.pg_name`), validated and quoted. Values are always bound. Never `select *`
  from a user table.
- Rich-text values change only through `richtext_save`.

## Stack rules

- sqlx runtime queries only; no `query!` macros (the build must not need a database).
- No front-end framework, no CSS framework, no ORM, no extra services.
- Tiptap: MIT packages only; no Cloud, no Pro extensions, no Hocuspocus.
- Take current stable versions with `cargo add` / `npm install`, then read the documentation
  of the version you installed. Do not write APIs or version numbers from memory.
- No inline scripts, no eval, no `hx-on` attributes. The CSP in the spec must hold.
- The application is a single process; collaboration rooms live in memory.

## Commands

```
scripts/dev-db.sh                 start PostgreSQL 18 for development and tests
cargo run -- migrate              apply sql/0*.sql
cargo run -- set-password system  set the master password
cargo run -- serve                run the server
npm run build                     type-check and bundle web/ into static/dist/
cargo test                        unit and integration tests
npm run e2e                       Playwright end-to-end tests
scripts/verify.sh                 everything; prints VERIFY OK on success
```

## Working rules

- Follow the order of work in `implementation2.md` section 14. Commit after each phase with a
  message that says what now works.
- Stay inside the scope of `implementation.md` section 1 as extended by
  `implementation2.md` section 4. Do not add features that are out of scope or unlisted.
- Do the collaboration spike (section 15, phase 5) before building on it.
- Test permission behaviour with ordinary users; the master sees everything.
- Write a test with each feature, not at the end. A feature without a passing test from
  section 14 is not done.
- Run `cargo clippy --all-targets -- -D warnings` and `cargo fmt` before each commit.
- If a requirement cannot be met as written, do not silently substitute something else:
  implement the closest correct behaviour, and record the deviation and its reason for the
  final report.
- If something in the specification contradicts the SQL files, the SQL files are right.
  Note the contradiction in the final report.

## User interface

- The bar is Notion and Confluence: calm, consistent, keyboard-friendly, no default browser
  or library styling visible. Their interaction model is the reference; their branding,
  icons and illustrations are not to be copied.
- All colours, sizes and radii come from the tokens in `web/styles/tokens.css`. Light and
  dark must both be complete.
- Every screen has an empty state, a loading state and an error state.
- Carry out the visual review loop of section 12 by actually opening the screenshots.

## Done

Done means the definition of done in `implementation3.md` section 9 holds and its evidence,
including the full output of `scripts/verify.sh` ending in `VERIFY OK`, has been shown.
