# Facets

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
- Also included: workflows with an editor for the administrator, full-text search over
  documents, tickets and messages, a quick-open palette (`Ctrl/Cmd+K`), an activity list
  per object, and a trash with restore.

It is one Rust binary with the web assets and database migrations built in, plus
PostgreSQL 18. Row-level security in the database enforces permissions.

## Requirements

- PostgreSQL 18.
- Docker with Compose, or the release binary and a systemd host.
- Building from source needs Rust (stable, edition 2024) and Node.js 22 or later.

## Quick start with Compose

```sh
cp .env.example deploy/.env        # set the three passwords and PUBLIC_URL
docker compose -f deploy/compose.yaml up -d --build
docker compose -f deploy/compose.yaml exec app facets migrate
docker compose -f deploy/compose.yaml exec app facets set-password system
```

Open `PUBLIC_URL` (by default http://localhost:8080). Sign in as `system` with the password
you just set. This is the master account. It creates users and groups under **Users and
groups** in the account menu.

On first start with an empty volume, `deploy/init-db.sh` creates the roles, the database
and the schema:

- `facets_owner` owns the schema and runs the migrations.
- `facets_app` is the application role and is subject to row-level security.

Because `MIGRATE_DATABASE_URL` is set in the Compose file, `facets serve` also applies
pending migrations when it starts.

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
3. Install the systemd unit from `deploy/facets.service`. Its header comment lists the
   steps.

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
| `MIGRATE_DATABASE_URL` | unset | Connection as the owner `facets_owner`. Required by `migrate`. When set, `serve` migrates on start |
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

## Upgrading

1. Take a backup.
2. Run `git pull` (or fetch the new release), then
   `docker compose -f deploy/compose.yaml up -d --build`.
3. Run `docker compose -f deploy/compose.yaml exec app facets migrate`. With
   `MIGRATE_DATABASE_URL` set, the new process has already migrated on start.

The server refuses to start while migrations are pending and it has no owner connection to
apply them. Migrations are versioned and are applied once each.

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

- `src/` holds the server: Axum, maud templates, htmx and sqlx.
- `web/` holds the browser code: the shell, the Tiptap editor island and the Tabulator grid
  island.
- `sql/` holds the migrations.
- `implementation.md` is the specification.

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

It prints `VERIFY OK` as its last line only when every step passed. A run takes about 25
minutes: the two quiet-period tests replay a browser session with real idle gaps (five
rounds of about 100 seconds each).

## Diagnostics

Every request is logged with its duration (`ms`) and the time it waited for a database
connection (`pool_wait_ms`). The server also logs:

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

## Licences

The icons are from [Lucide](https://lucide.dev) under the ISC licence (`web/icons/LICENSE`).
