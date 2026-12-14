# Facets

**Website:** https://bleiglanz.github.io/Facets/

Facets is a self-hosted team workspace. Spaces, documents, tables, channels and tickets
live in one sidebar tree and share one data model.

- **Documents** are edited together in real time, with carets and presence.
- **Tables** have typed columns, relations between tables, inline editing, sorting,
  filtering and a row page with rich-text fields.
- **Live updates:** changes appear for everyone without a reload.
- **Channels and direct messages** with threads and unread counts; **comments** on
  documents, rows and tickets.
- **Tickets** in every space, with a workflow, an assignee, a board and "My tickets".
- **Files** attached to documents, rows and messages, and images in text.
- **Views:** saved grids, boards, calendars and charts on tables and tickets, which can be
  embedded in documents.
- **Mentions and links** with `@`, an **inbox** for mentions, assignments, replies and
  state changes, and "Make a ticket from this".
- **Sharing** works on any space, document, table, row, channel or ticket, for users and
  groups, with the levels view, comment, edit and full access.
- Also included: workflows with an editor for the administrator, search over titles and
  over the text of documents, tickets and messages (German and English word forms, small
  typing errors, results while typing), a quick-open palette (`Ctrl/Cmd+K`), an activity
  list per object, and a trash with restore.

It is one Rust binary with the web assets and database migrations built in, plus
PostgreSQL 18. Row-level security in the database enforces permissions.

## Contents

- [Screenshots](#screenshots)
- [How it works](#how-it-works)
- [Requirements](#requirements)
- [Quick start with Compose](#quick-start-with-compose)
- [Running without Docker](#running-without-docker)
- [Configuration](#configuration)
- [Single instance](#single-instance)
- [Backup and restore](#backup-and-restore)
- [Upgrading](#upgrading)
- [Development](#development)
- [Verification](#verification)
- [Load test](#load-test)
- [Diagnostics](#diagnostics)
- [Limits](#limits)
- [Licences](#licences)

## Screenshots

Every screen exists in a light and a dark theme and in a narrow layout. The pictures below
are taken by the end-to-end tests (`e2e/07-screens.spec.ts`, `e2e/20-screens-part2.spec.ts`);
all of them are in `e2e/screenshots/`.

| | |
|---|---|
| A document, edited together | A table with typed columns |
| ![Document](e2e/screenshots/03-document-desktop-light.png) | ![Table](e2e/screenshots/05-table-desktop-light.png) |
| A channel with a thread | A ticket board |
| ![Channel and thread](e2e/screenshots/20-channel-thread-desktop-light.png) | ![Board](e2e/screenshots/25-board-desktop-light.png) |
| A chart view | A view embedded in a document |
| ![Chart](e2e/screenshots/27-chart-desktop-light.png) | ![Embedded view](e2e/screenshots/23-document-embed-desktop-light.png) |
| The inbox, dark theme | The workflow editor, dark theme |
| ![Inbox](e2e/screenshots/29-inbox-desktop-dark.png) | ![Workflow editor](e2e/screenshots/30-workflow-matrix-desktop-dark.png) |

## How it works

### One data model

Everything a user can name is an **object**: a space, a document, a table, a row, a
channel, a message, a ticket, a file or a saved view. Each object has a kind (its *facet*),
a container, an access list and, where the kind has one, a workflow state. A catalog in the
database (`facet_def`, `column_def`) describes the columns of every kind, including the
tables users create, so the same code renders a row form, a ticket page and a grid.

Because all kinds share the object table, the general features work on all of them:
sharing, the trash, the activity list, search, mentions and links, and live updates.

### Permissions are enforced by the database

The server connects as the role `facets_app`, which is subject to row-level security.
Every request runs in one transaction that begins by setting the signed-in principal
(`set_config('app.principal', …)`); from then on PostgreSQL shows that request only the
rows its user may read. An object the user may not see is simply absent, so the answer is
"not found", in a page, a search result, a count or a chart alike.

Structural changes (create, move, delete, restore, share, columns, state, saving rich
text) go through SQL functions that check rights themselves. The application role cannot
write the object table directly, and the server never connects as the schema owner while
serving requests. A table or view that hides rows from the reader says that it may be
incomplete.

### Server-rendered pages with three islands

Pages are rendered on the server with [maud](https://maud.lambda.xyz) and navigated with
[htmx](https://htmx.org). Three parts of the page are browser programs of their own:

- the rich-text editor ([Tiptap](https://tiptap.dev), MIT packages only);
- the grid ([Tabulator](https://tabulator.info));
- boards, calendars and charts ([SortableJS](https://sortablejs.github.io/Sortable/),
  [Chart.js](https://www.chartjs.org)).

There is no front-end framework and no CSS framework. All colours, sizes and radii come
from `web/styles/tokens.css`. The bundle is built with esbuild and embedded in the binary
under content-hashed names.

### Collaboration and live updates

Rich text is a CRDT ([Yjs](https://yjs.dev) in the browser, [yrs](https://docs.rs/yrs) on
the server), synchronised over a WebSocket. A document's room lives in the memory of the
server while someone has it open; it is saved two seconds after the last change and on
shutdown, together with a plain-text projection for search and the mentions and embeds
found in it.

Everything else updates through one server-sent event stream per page. The database
announces each change with `NOTIFY`; the server holds one listening connection and passes
an event on only to the pages whose user may read the object it concerns.

A page that loses its stream catches up. Every event carries an id: a token of this start
of the server and a running number. The server keeps the last 10,000 events in memory; a
stream that comes back with the id it saw last is sent what it missed and may read, up to
500 events. When the server cannot know what was missed (it was restarted, the events are
no longer kept, or its listening connection to PostgreSQL was interrupted) it sends
`resync` instead, and the page fetches what it shows again.

A message list does not answer each event with a request of its own. It collects the
messages its events name for 150 ms, plus up to 200 ms that differ from reader to reader,
and asks for them in one request (`/ui/messages/{container}/changed`). The rendered text
of a message is kept in memory by message and edit time and shared by all readers; the
controls around it, and the text of a message that mentions someone, are rendered for
each reader.

### Views

A saved view is a specification (columns, filters, sorts, grouping, aggregates) stored as
an object. The server validates it against the catalog of its source and compiles it to
SQL: identifiers come only from the catalog, values are always bound. The query runs as
the person looking, so two people with different rights can see different numbers in the
same chart, and a view embedded in a document shows "No access" to a reader without rights
on its source.

### Files

Uploads are streamed to `FILES_DIR` under their SHA-256, so identical content is stored
once, and the size limit is enforced while the upload arrives. A file is an object
attached to a document, row, message or ticket and follows that object's rights. Downloads
always carry `X-Content-Type-Options: nosniff` and a sandboxing policy; only content that
really is PNG, JPEG, GIF or WebP is shown inline, whatever type the upload claimed.

### Security

- Passwords are hashed with Argon2id. Sign-in is rate-limited, and success and failure
  give one message.
- Sessions are server-side, in an `HttpOnly`, `SameSite` cookie that is `Secure` under
  HTTPS. Changing a password ends the other sessions.
- Every state-changing request and every WebSocket must come from the origin in
  `PUBLIC_URL`.
- A strict Content-Security-Policy: no inline scripts, no `eval`, no third-party origins.
- Message content is a closed set of nodes and marks, validated and rendered by the
  server.

### Tags

A tag is an object of its own in a space, with a name that is unique within the space and
one of eight colours. It can be put on everything: spaces, documents, tables, rows,
tickets, channels, files and, by their author, messages. The link is an edge of kind `tag`
(`sql/05_tags.sql`), not a column, so no table needs a tag column. `tags_set` replaces the
tags of an object and keeps the ones the caller cannot see; a tag of a space someone cannot
read stays invisible to them everywhere.

The tag button under a title opens a picker that also creates a tag. A tag's page
(`/g/<id>`) lists what carries it by kind, the Tags tab of a space lists its tags with
their use, `#name` in the palette finds a tag, the search page narrows its results by one,
and every grid, board, calendar and chart filters by tags ("has any of", "has all of",
"has none of"). A deleted tag disappears from everything and comes back with its uses when
it is restored from the trash.

### Templates and copies

`object_copy` (`sql/06_templates.sql`) makes a deep copy of a document (with the pages below
it), a table (columns, options and saved views, with every id in a view's configuration
replaced by the one of the copy; rows only when asked) or a space (recursively, with its
channels but without messages and tickets). Relations between copied rows point to the
copies, permissions are not copied, and what the caller cannot read is left out. "Duplicate"
in the "⋯" menu is this function with the rows included.

A template is a named blueprint kept in a hidden space that everyone can read. "Save as
template" copies a document, a table (without rows) or a space into it; "From template…" in
the "+" menus and on a space's page opens the gallery and copies the chosen blueprint to
where the menu belongs. Whoever saved a template can rename it, edit its blueprint like any
other page, and delete it. Five templates ship with the application (Project, CRM, Meeting
notes, Decision record, Inventory); they are JSON in the binary (`src/builtin/templates.json`)
and are installed at the first start through the same public functions.

### Search

Titles are found by trigrams (`pg_trgm`): a part of a title, its first letters while
typing, or a word with a wrong letter. Text is found by PostgreSQL full-text search in the
German and the English analysis at once, because content is mixed: "Rechnung" finds
"Rechnungen", "invoice" finds "invoices", "Häuser" finds "Haus". Title matches stand
before text matches. Inputs shorter than three characters match the start of titles only.

The operators behind this are not leakproof, so PostgreSQL will not use an index for them
through row level security. The two candidate functions `search_titles` and `search_text`
(`sql/04_search.sql`) therefore run as the schema owner, use the indexes, and apply the
rule of the read policy themselves; they return ids and a rank only, and everything shown
is read through row level security as everywhere else.

`cargo test --test search_perf -- --ignored --nocapture` generates 50,000 documents and
measures palette queries (it takes several minutes and is not part of `scripts/verify.sh`).

## Requirements

- PostgreSQL 18 with the `pg_trgm` extension available (it is part of the standard
  distribution and of the official container image). The migration creates it as the
  database owner; where that is refused, create it once as a superuser:
  `create extension pg_trgm schema facets;`.
- Docker with Compose, or the release binary and a systemd host.
- Building from source needs Rust (stable, edition 2024) and Node.js 22 or later.

## Quick start with Compose

```sh
cp .env.example deploy/.env        # set the three passwords and PUBLIC_URL
docker compose -f deploy/compose.yaml up -d --build
docker compose -f deploy/compose.yaml exec app facets set-password system
```

Open `PUBLIC_URL` (by default http://localhost:8080). Sign in as `system` with the password
you just set. This is the master account. It creates users and groups under **Users and
groups** in the account menu.

On first start with an empty volume, `deploy/init-db.sh` creates the roles, the database
and the schema:

- `facets_owner` owns the schema and runs the migrations.
- `facets_app` is the application role and is subject to row-level security.

Migrations are a step of their own. The Compose file runs them in the one-shot service
`migrate` before the application starts; only that service gets the owner's connection
(`MIGRATE_DATABASE_URL`). The running server connects as `facets_app` and never holds the
owner's password.

For HTTPS, put a reverse proxy in front. `deploy/Caddyfile.example` is a complete Caddy
configuration. WebSocket and server-sent events pass through it without extra settings.
It also sets the request size limit that uploads need; keep it a little above
`MAX_UPLOAD_BYTES`.
Set `PUBLIC_URL` to the `https://` address so that cookies are marked `Secure` and the
origin check matches.

## Running without Docker

1. Build the binary with `npm ci && npm run build && cargo build --release`. The result is
   `target/release/facets`.
2. As a superuser, run `deploy/init-db.sh` with `FACETS_OWNER_PASSWORD` and
   `FACETS_APP_PASSWORD` set.
3. Install the systemd units `deploy/facets.service` and `deploy/facets-migrate.service`.
   Their header comments list the steps. The second applies pending migrations before
   every start of the first, from an environment file of its own
   (`/etc/facets/migrate.env`) that holds the owner's connection.

The command line:

```
facets serve                  run the server
facets migrate                apply pending migrations (needs MIGRATE_DATABASE_URL)
facets set-password <user>    set a password; reads it from the terminal, or stdin if piped
```

`facets serve` handles `SIGTERM` gracefully. It stops accepting connections, saves open
documents, closes WebSocket and event streams, and exits. `GET /healthz` answers `200 ok`.

## Configuration

All configuration comes from the environment. `.env.example` documents every variable.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | Connection as the application role `facets_app` |
| `MIGRATE_DATABASE_URL` | unset | Connection as the owner `facets_owner`. Read by `migrate` only; `serve` never uses it and warns when it is set |
| `TRUST_FORWARDED_FOR` | `false` | `true` behind a reverse proxy that sets `X-Forwarded-For`: the login limit counts by the client address the proxy names. Leave it off while clients can reach the port directly |
| `BIND_ADDR` | `0.0.0.0:8080` | Listen address |
| `PUBLIC_URL` | `http://localhost:8080` | The address users open. Used for the origin check, `Secure` cookies and the CSP |
| `SESSION_TTL_DAYS` | `14` | Sliding session lifetime |
| `LOG_FORMAT` | `text` | `text` or `json` |
| `DB_MAX_CONNECTIONS` | `20` | Pool size |
| `FILES_DIR` | `data/files` | Directory for uploaded files (content-addressed). The Compose file uses the `files` volume at `/var/lib/facets/files` |
| `MAX_UPLOAD_BYTES` | `26214400` | Largest upload accepted (25 MB). A reverse proxy in front must allow slightly more; see `deploy/Caddyfile.example` |

## Single instance

**Run exactly one Facets process per database.** Collaborative editing rooms live in the
memory of that process. Two instances against the same database would edit the same
document in separate rooms, and one would overwrite the other's saves. Do not scale the
`app` service and do not put a load balancer across several copies. One process serves a
team comfortably. For availability, rely on a quick restart; documents are saved two
seconds after the last change and on shutdown.

## Backup and restore

The state is in two places that belong together: the `facets` database, and the files
directory (`FILES_DIR`, the `files` volume in the Compose file), which holds the bytes of
uploaded files under their content hash. The database says which files exist; without the
directory their downloads fail, and a directory without its database is a pile of
unnamed blobs. **Always back up and restore both, as one set.**

Take the database first and the files second: a file uploaded in between is then in the
archive without a row, which is harmless. The other order could leave a row without its
bytes.

```sh
# backup: the database (custom format, compressed), then the files
docker compose -f deploy/compose.yaml exec -T db \
  pg_dump -U facets_owner -d facets -Fc > facets-$(date +%F).dump
docker compose -f deploy/compose.yaml exec -T app \
  tar -C /var/lib/facets/files -cf - . > facets-files-$(date +%F).tar

# restore both into an empty database created by init-db.sh and an empty files volume
docker compose -f deploy/compose.yaml stop app
docker compose -f deploy/compose.yaml exec -T db \
  pg_restore -U facets_owner -d facets --clean --if-exists --no-owner --role=facets_owner < facets-2026-12-01.dump
docker compose -f deploy/compose.yaml run --rm -T --no-deps --entrypoint tar app \
  -C /var/lib/facets/files -xf - < facets-files-2026-12-01.tar
docker compose -f deploy/compose.yaml start app
```

Stop the app during a restore so that no open document saves over restored state. Files
are never changed once written (a new upload with the same content reuses the stored
bytes), so an incremental copy of the directory, for example with `rsync`, is safe at any
time. Without Docker, back up the directory named by `FILES_DIR` the same way.

For a host without Docker, `deploy/facets-backup.sh` with `deploy/facets-backup.service` and
`deploy/facets-backup.timer` does this once a day: it writes `facets-<time>.dump` and
`facets-files-<time>.tar.gz` to `/var/backups/facets`, checks that the dump can be read, and
removes archives older than seven days. The header of the service file lists the
installation steps. These archives are on the same disk as the data; copy them elsewhere,
or snapshot the disk, to survive the loss of the machine.

## Upgrading

1. Take a backup.
2. Run `git pull` (or fetch the new release), then
   `docker compose -f deploy/compose.yaml up -d --build`. The service `migrate` applies
   the pending migrations before the application starts. Without Docker, install the new
   binary and `systemctl restart facets`; `facets-migrate.service` does the same.

The server refuses to start while migrations are pending: it does not apply them itself.
Migrations are versioned and are applied once each.

### From a database made before schema v2

Schema v2 (11 December 2026) is a new baseline, not a migration: **there is no upgrade from
an earlier database, and its content cannot be carried over.** `facets migrate` and
`facets serve` recognise such a database and stop with a message that says so; nothing is
changed in it. To move on, the database and the files are created anew:

```
# 1. Keep a last backup of the old instance (see "Backup"), if anything in it matters.
# 2. Stop everything and remove both volumes: the database and the stored files.
docker compose -f deploy/compose.yaml down -v
# 3. Start as for a first installation: the empty volume gets roles, database and schema
#    from deploy/init-db.sh, and the application applies the schema on start.
docker compose -f deploy/compose.yaml up -d --build
# 4. Set the master password again; users, spaces and content start empty.
docker compose -f deploy/compose.yaml exec app facets set-password system
```

Where the PostgreSQL server is shared and its volume has to stay, drop and recreate the
database alone as a superuser, and empty the files directory (`FILES_DIR`):

```sql
drop database facets with (force);
create database facets owner facets_owner;
alter role facets_owner in database facets set search_path = facets;
alter role facets_app   in database facets set search_path = facets;
\c facets facets_owner
create schema facets authorization facets_owner;
```

For development, `scripts/dev-db.sh --reset` drops and recreates the development database.

## Development

```
scripts/dev-db.sh                 start PostgreSQL 18 (local binaries or a container); prints the environment
cargo run -- migrate              apply sql/0*.sql
cargo run -- set-password system  set the master password
npm run build                     type-check and bundle web/ into static/dist/
cargo run -- serve                run the server (rebuild after npm run build: assets are embedded)
cargo test                        unit and integration tests (each test gets a fresh database)
npm run e2e                       Playwright end-to-end tests
```

The layout of the code:

| Path | Content |
|---|---|
| `sql/` | The schema v2 baseline `01_core.sql`, `02_facets.sql`, `03_seed.sql` (schema, row-level security, functions, starter content), the migrations after it from `04` on, and the smoke test `99_smoke.sql` |
| `src/model/` | Queries, one module per kind of object |
| `src/routes/` | HTTP handlers: pages, htmx fragments under `/ui/`, the JSON API under `/api/` |
| `src/views/` | maud templates |
| `src/auth/` | Passwords, sessions, the origin check, security headers, the sign-in rate limit |
| `src/collab/` | Collaboration rooms, the y-sync protocol, saving rich text |
| `src/live.rs` | `LISTEN`/`NOTIFY` fanned out to event streams |
| `src/db.rs` | The pool, the per-request transaction and error mapping |
| `web/` | TypeScript for the shell and the islands; `web/styles/` holds the CSS and the design tokens |
| `tests/` | Integration tests; each test gets a fresh database and a real server |
| `e2e/` | Playwright tests, the screenshots and the record of their review |
| `deploy/` | Dockerfile, Compose file, database initialisation, systemd unit, Caddy example |
| `scripts/` | The development database and `verify.sh` |
| `implementation.md`, `implementation2.md` | The specification |

Rules that hold throughout the code:

- Queries are sqlx runtime queries, so the build needs no database.
- The baseline files `sql/01` to `sql/03` and every applied migration are never edited; a
  database change is the next numbered file from `sql/04_…` on, with a check in
  `sql/99_smoke.sql`.
- An empty result means "not found or not allowed" and is answered with 404.
- Permission behaviour is tested with ordinary users, because the master sees everything.

To run one test file: `cargo test --test tickets`, or
`npx playwright test e2e/14-tickets.spec.ts`.

## Verification

```sh
TEST_ADMIN_URL=postgres://postgres@localhost:5455/postgres scripts/verify.sh
```

The script runs these steps and stops at the first failure:

1. Formatting, clippy, and the front-end type-check and bundle.
2. A fresh database with the migrations and `sql/99_smoke.sql`.
3. All Rust tests, including the quiet-period regression test `tests/quiet_stall.rs`.
4. The Playwright tests against a freshly started server, including the browser twin of
   that test, `e2e/08-quiet-stall.spec.ts`.
5. A container build: Docker, or Podman when Docker is missing. It prints `DOCKER SKIPPED`
   when neither is available.
6. `cargo audit` and `npm audit`: known vulnerabilities in the dependencies. This step
   needs the network and `cargo install cargo-audit --locked`.

It prints `VERIFY OK` as its last line only when every step passed. A run takes about 25
minutes: the two quiet-period tests replay a browser session with real idle gaps (five
rounds of about 100 seconds each).

## Load test

```sh
scripts/dev-db.sh        # PostgreSQL 18 for development
scripts/loadtest.sh      # seeds its own database, runs 100 to 2,000 users and a fault run
```

`tools/loadtest` creates the data set through the application, simulates users who hold an
event stream and open pages, post, edit cells, open a dashboard, type in a shared document
and search, and writes the numbers to `target/loadtest/results.md`. A full run takes about
50 minutes; `LOAD_STEPS=100 LOAD_SECS=60 scripts/loadtest.sh` is a short one. It is not part
of `scripts/verify.sh` and never fails a build. The measurements of this version, the first
limit and its cause are in [docs/loadtest.md](docs/loadtest.md).

## Diagnostics

Every request is logged with its duration (`ms`) and the time it waited for a database
connection (`pool_wait_ms`); the response carries that wait as `Server-Timing: pool;dur=…`.
The server also logs:

- the pool gauges (size, idle, waiting) when a wait for a connection exceeds 200 ms;
- a snapshot of `pg_stat_activity` when a request runs longer than a second;
- a watchdog warning when the runtime was blocked for more than 250 ms.

Two limits keep one stuck request from holding up others. The database ends a transaction
of the application role that sits idle for 15 seconds, and a lock wait gives up after 5
seconds (both are set by `deploy/init-db.sh`). A request that gets no database connection
within 5 seconds, or no lock, is answered with 503 and the browser shows "The server is
busy. Try again in a moment."

A browser opens at most six HTTP/1.1 connections to one host, and every open page holds
one for live updates. The server therefore keeps at most three live-update streams per
session; an older page is told to give its stream up and takes it back when it is used
again.

## Limits

- One server process per database (see [Single instance](#single-instance)).
- No e-mail: notifications appear in the inbox only, and the administrator sets passwords.
- No single sign-on; accounts are local user names and passwords.
- No public links: every reader needs an account.
- The interface is in English.

## Licences

Facets is released under the [MIT licence](LICENSE).

Third-party parts keep their own licences. The icons are from [Lucide](https://lucide.dev)
under the ISC licence (`web/icons/LICENSE`). Tiptap, Tabulator, Yjs, SortableJS and
Chart.js are MIT-licensed; htmx is under the 0BSD licence.
