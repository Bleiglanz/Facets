# Facets: implementation specification

Facets is a self-hosted team workspace: spaces, collaboratively edited documents and
database-style tables, with one permission system, one history and one live-update channel
underneath. This document specifies the web application. The data model already exists and is
tested; it lives in `sql/` and is the foundation you build on, not something to redesign.

Build the whole application described here in one pass. The result must be a deployable
Rust/Axum web application on PostgreSQL 18 whose user interface is comparable in quality and
interaction model to Notion or Confluence.

Read this file to the end before writing code. `CLAUDE.md` holds the standing rules; this file
holds the what and the how.

---

## 1. Scope

### In scope

- Login with username and password, sessions, account page (change password).
- One master account (the system principal) that creates users and groups.
- Spaces, nested documents and tables in a sidebar tree: create, rename, move, delete, restore.
- Documents with real-time collaborative rich-text editing and presence.
- Tables with typed columns, inline editing, sorting, filtering, relations between tables,
  and a row page with collaborative rich-text fields.
- Live updates: a change by one user appears for others without reload.
- Sharing: restrict a space, document, table or row; grant rights to users and groups.
- Document workflow (draft, review, approved) with state badge and transitions.
- Search across documents and navigation titles; quick-open palette.
- Activity list per object from the log.
- Trash with restore.
- Deployment artefacts: Dockerfile, Compose file, configuration, README.

### Out of scope (do not build)

Tickets, chat, comments, file uploads and images, mentions and embeds, dashboards and charts,
page history with snapshots, public links, e-mail, SSO, multi-tenancy, multi-instance
operation, mobile apps, import/export, internationalisation (the UI is English only).

If a feature is not listed under "In scope", leave it out, however natural it seems.

---

## 2. What is given

```
CLAUDE.md
implementation.md
sql/
  01_core.sql         data model, permissions, workflow, log, catalog functions
  02_seed.sql         bootstrap data: system principal, "everyone", spaces, starter content
  03_milestone1.sql   login, notifications, column rename/drop, rich-text save
  04_app.sql          sessions, navigation view, rights helpers, groups, restore, search index
  99_smoke.sql        psql test script for all of the above; rolls back
```

Files 01 to 04 are migrations, applied in name order. They have been loaded and tested
together with `99_smoke.sql`. **Do not edit them.** If the application needs something the
database lacks, add `sql/05_<name>.sql` (and so on) in the same style, and extend
`99_smoke.sql` with a check for it.

Read all five SQL files before designing anything. The comments in them are part of the
specification.

---

## 3. Stack

| Concern | Choice |
|---|---|
| Language, runtime | Rust (stable), Tokio |
| Web framework | Axum, tower, tower-http |
| HTML | maud (server-rendered), htmx for partial updates |
| Database access | sqlx with the PostgreSQL driver, **runtime queries only** (no `query!` macros) |
| Passwords | `argon2` crate, Argon2id |
| Rich-text editor (browser) | Tiptap (MIT packages only) with its Yjs collaboration extension |
| CRDT (server) | `yrs`, speaking the y-websocket sync protocol over an Axum WebSocket |
| Data grid (browser) | Tabulator |
| Front-end build | esbuild via npm scripts; Node is a build-time dependency only |
| End-to-end tests | Playwright |

Rules for dependencies:

- Add crates with `cargo add` and npm packages with `npm install`, taking the current stable
  release. Do not write version numbers or API calls from memory: read the crate's docs.rs
  page or the package's documentation for the version you actually installed.
- Tiptap: use only MIT-licensed packages. No Tiptap Cloud, no Pro extensions, no account or
  token. No Hocuspocus; the browser uses the standard `y-websocket` provider.
- No front-end framework (no React, Vue, Svelte). The two islands are plain TypeScript modules.
- No CSS framework. Hand-written CSS with custom properties (section 12).
- No ORM, no Redis, no message broker, no second service. One binary plus PostgreSQL.

---

## 4. Repository layout

Create this structure. Names may be refined, the separation may not.

```
Cargo.toml
package.json, tsconfig.json
src/
  main.rs            CLI: serve | migrate | set-password <username>
  config.rs          environment configuration
  db.rs              pool, per-request transaction, error mapping
  migrate.rs         migration runner
  auth/              login, sessions, rate limit, extractors
  model/             queries: nodes, documents, tables, rights, admin
  routes/            pages, fragments, json api, events (SSE), collab (WebSocket)
  collab/            rooms, y-sync protocol, persistence, projection
  views/             maud templates: layout, sidebar, pages, dialogs, components
web/
  app.ts             shell behaviour: sidebar, palette, dialogs, toasts, SSE client
  editor.ts          Tiptap island
  grid.ts            Tabulator island
  styles/            tokens.css, base.css, components.css, editor.css, grid.css
  icons/             SVG icons (Lucide, ISC licence)
static/dist/         build output (git-ignored), embedded into the binary
tests/               Rust integration tests
e2e/                 Playwright tests and screenshots
deploy/              Dockerfile, compose.yaml, init-db.sh, Caddyfile.example, facets.service
scripts/             verify.sh, dev-db.sh, pg-shim-uuidv7.sql
README.md, .env.example, .gitignore
sql/                 as given
```

---

## 5. Database setup

### Roles and schema

| Role | Purpose |
|---|---|
| `facets_owner` | Login. Owns the schema, all tables and all functions. Runs migrations. Bypasses RLS. |
| `app_user` | No login. The role all RLS policies and grants are written for. |
| `facets_app` | Login. Member of `app_user`. The running application connects as this role. |

`deploy/init-db.sh` (run once as a superuser; used by the Compose file through
`docker-entrypoint-initdb.d`) must do exactly this, with passwords from the environment:

```sql
create role app_user nologin;
create role facets_owner login password :'owner_pw';
create role facets_app   login password :'app_pw' in role app_user;
grant app_user to facets_owner;                 -- needed by sql/99_smoke.sql
create database facets owner facets_owner;
alter role facets_owner in database facets set search_path = facets;
alter role facets_app   in database facets set search_path = facets;
\c facets facets_owner
create schema facets authorization facets_owner;
```

The `search_path` setting matters: the migrations create everything in the current schema and
pin it into every `security definer` function.

Because `facets_app` is a member of `app_user`, it inherits the grants and the policies apply
to it. The application never issues `SET ROLE`.

### PostgreSQL version

PostgreSQL 18 is required: the schema uses the built-in `uuidv7()`. At startup and before
migrating, check `server_version_num >= 180000` and fail with a clear message otherwise.

For tests only: if the test database server is older than 18, the test harness may install
`scripts/pg-shim-uuidv7.sql` into the schema before migrating and must print a visible
warning. The shim must never be applied by `facets migrate` or in any deployment path.

```sql
-- scripts/pg-shim-uuidv7.sql (tests on PostgreSQL < 18 only)
create function uuidv7() returns uuid language sql volatile as $$
  select (lpad(to_hex((extract(epoch from clock_timestamp()) * 1000)::bigint), 12, '0')
          || '7' || substr(encode(uuid_send(gen_random_uuid()), 'hex'), 14))::uuid
$$;
```

### Migration runner (`facets migrate`)

- Connects with `MIGRATE_DATABASE_URL` (the owner role).
- Takes `pg_advisory_lock`, creates `schema_migration (name text primary key, applied_at
  timestamptz not null default now())` if missing.
- The files `sql/[0-8]*.sql` are embedded in the binary at compile time. `99_smoke.sql` is a
  test, never a migration.
- For each file not yet recorded, in name order: send the file **unchanged** over the simple
  query protocol (`sqlx::raw_sql`), then record it. The files contain their own
  `begin; … commit;`, so do not wrap them in another transaction.
- Verify `current_schema() = 'facets'` before running anything.
- `facets serve` runs the migrations first when `MIGRATE_DATABASE_URL` is set, and otherwise
  refuses to start if migrations are pending.

---

## 6. Data model primer

Everything is an **object**: one row in `object` plus exactly one row in the table of its
**facet** (its type). The master row carries what all types share: container, permissions,
workflow state, creator, deletion mark.

| Facet | Table | Notes |
|---|---|---|
| `principal` | `principal` | Users, groups, services. Live in the `Directory` space. |
| `space` | `space` | Container. Root spaces have no container. |
| `document` | `document` | `title`, `body` (plain-text projection of the rich text). May contain documents. |
| `datatable` | `datatable` | Definition of a user table. Contains its rows. |
| `row_<n>` | `row_<n>` | One generated facet and physical table per user table. |

Catalog: `facet_def` lists facets, `column_def` lists columns with a stable `id`, a display
`name`, the physical `pg_name` (`c_<id>` for user columns), a `kind` and an optional `role`.
Column kinds: `text`, `integer`, `numeric`, `boolean`, `date`, `timestamp`, `richtext`,
`relation`.

Containment (`object.container_id`) is a strict tree and carries navigation and permission
inheritance. Rights are a bitmask: read 1, comment 2, write 4, admin 8.

### What the application role may do directly

- `select` on all facet tables, `object`, `node`, `edge`, `op`, `richtext_state`, the catalog
  and workflow tables, `membership`, `core_ref`. RLS filters every one of them.
- `update` on `space`, `document` and every `row_<n>` table (RLS requires the write right).
  Changes are logged by trigger.
- Full access to `session`.
- **Nothing else.** No insert or delete on facet tables, no write on `object`, `acl*`,
  `credential`, `membership`, the catalog. Those go through functions.

### Function reference

All functions check rights themselves and raise SQLSTATE `42501` when the caller lacks them.

| Function | Purpose | Needs |
|---|---|---|
| `auth_lookup(name)` | id and password hash for login; the only call allowed before a principal is set | none |
| `auth_set_password(principal, hash)` | store an Argon2id PHC string | master, or self |
| `principal_create(kind, name)` | create user, group or service | master |
| `group_set_member(group, member, bool)` | add or remove a group member | master |
| `space_create(name, container default null)` | create a space; a root space when container is null | write on container; master for roots |
| `document_create(container, title, body default '')` | create a document | write on container |
| `datatable_create(container, name)` | create a table and its row facet | write on container |
| `datatable_rename(table, name)` | rename a table | owner or admin |
| `datatable_add_column(table, name, kind, target_table default null)` | add a column; returns the column id | owner or admin |
| `facet_rename_column(column_id, name)` | rename a column (display name only) | owner or admin |
| `facet_drop_column(column_id)` | soft-drop a column | owner or admin |
| `row_create(table, vals jsonb default '{}')` | create a row; `vals` keyed by **display name** | write on table |
| `object_move(obj, container)` | move; refuses cycles and root objects | write on both |
| `object_delete(obj)` | soft-delete with subtree | write |
| `object_restore(obj)` | restore exactly that deletion | write |
| `object_set_state(obj, state_name)` | workflow transition | the transition's right |
| `richtext_save(obj, column_id, state, text)` | store CRDT state and plain-text projection together | write |
| `acl_override(obj)` | make the object a permission override point | owner or admin |
| `acl_set_inherits(obj, bool)` | keep or break inheritance (caller stays admin) | owner or admin, override point |
| `acl_grant(obj, principal, rights)` | set a principal's rights; 0 removes | owner or admin, override point |
| `acl_info(obj)` | `is_override`, `inherits`, `source_object` | read |
| `acl_list(obj)` | principals with effective rights and a `direct` flag | owner or admin |
| `my_rights(obj)` | the caller's rights as the UI should treat them; 0 if unknown or unreadable | none |
| `scope_incomplete(container)` | true if the subtree holds parts the caller cannot read | read |
| `node_path(obj)` | breadcrumb, root first | (RLS) |
| `system_principal()`, `everyone_principal()`, `facet(name)` | constants and lookups | none |

"Owner or admin" means `may_admin`: the admin right, or the object's creator while they still
have write. The master (system principal) passes every check and sees every object.

Useful relations: `node` (id, container_id, facet, title, workflow_id, state_id, created_by,
created_at, deleted_at) covers all system-facet objects and is what the sidebar, breadcrumbs,
search and trash read. `core_ref` names the `home` and `directory` spaces.

### Rules that follow from the model

1. **RLS does not hide deleted objects.** Every listing query filters `deleted_at is null`
   (the trash page filters the opposite).
2. **A missing row means "not found or not allowed".** Answer 404 in both cases; never reveal
   that something exists.
3. **`acl_grant` and `acl_set_inherits` work only on override points.** The share dialog calls
   `acl_override` first when `acl_info.is_override` is false.
4. **Row values:** `row_create` takes display names; reads and updates use physical names
   from `column_def.pg_name`. Relation values are the target row's object id.
5. **The first non-dropped `text` column of a table (lowest `column_def.id`) is its primary
   column.** It is the row's title everywhere. The UI does not offer to drop it.
6. **Rich text is never written directly.** Columns of kind `richtext` (including
   `document.body`) change only through `richtext_save`.

---

## 7. Request lifecycle and database access

- One connection pool for `DATABASE_URL` (role `facets_app`).
- Every authenticated request runs in **one explicit transaction**. First statement:

  ```sql
  select set_config('app.principal', $1, true);
  ```

  `true` makes it transaction-local, so it must be the same connection and transaction as the
  queries that follow. Implement an Axum extractor that begins the transaction, sets the
  principal and hands out the transaction; commit on success, roll back on error.
- Unauthenticated code paths call only `auth_lookup` and the session lookup.
- Long-lived handlers (SSE, WebSocket) do not hold a transaction open. They open a short one
  per database action, each with the acting principal set.
- Error mapping, in one place:

  | SQLSTATE | Meaning | HTTP |
  |---|---|---|
  | `42501` | permission denied | 403 |
  | `P0001` | rule violated (message is user-presentable) | 422 |
  | `P0002`, no row | not found | 404 |
  | `23505` | duplicate (for example a column name) | 409 |
  | anything else | bug | 500, logged with a request id |

### Dynamic SQL for user tables

User tables have generated names, so queries against them are built at run time.

- Identifiers come **only** from the catalog (`facet_def.pg_table`, `column_def.pg_name`),
  are checked against `^[a-z_][a-z0-9_]*$` and are double-quoted. Request input never becomes
  an identifier; requests name columns by `column_def.id`.
- Values are always bound parameters.
- Never `select *` from a `row_<n>` table or its `v_row_<n>` view; list the columns from
  `column_def`. Adding or dropping a column changes the result shape, and a cached prepared
  statement would fail with "cached plan must not change result type". Also mark these
  queries non-persistent in sqlx.
- Join `object` for `deleted_at is null` and `created_at`.

---

## 8. Authentication and security

- **Hashing:** Argon2id with m = 19456 KiB, t = 2, p = 1, random 16-byte salt, PHC string.
  Hash and verify inside `spawn_blocking`.
- **Login:** `auth_lookup(username)`; verify; on unknown users verify against a fixed dummy
  hash so timing does not reveal existence. Same error message for both cases.
- **Rate limit:** in memory, at most 5 failed attempts per username and client address in
  15 minutes, then 429 until the window passes.
- **Sessions:** table `session`. The cookie `facets_sid` holds 32 random bytes, base64url;
  the table stores only the SHA-256. Cookie flags: `HttpOnly`, `SameSite=Lax`, `Path=/`, and
  `Secure` whenever `PUBLIC_URL` is https. Lifetime 14 days, sliding: refresh `last_seen` and
  `expires_at` at most once a minute. Delete the row on logout. Delete a principal's other
  sessions when their password changes and all of them when the user is deactivated. Purge
  expired rows hourly.
- **CSRF:** every state-changing request (anything but GET/HEAD) must carry an `Origin` (or
  `Referer`) that matches `PUBLIC_URL`; otherwise 403. Apply the same check to the WebSocket
  upgrade.
- **Headers on every response:** a Content-Security-Policy with `default-src 'self'`,
  `script-src 'self'`, `style-src 'self' 'unsafe-inline'`, `img-src 'self' data:`,
  `connect-src 'self'` plus the ws/wss form of the own origin, `frame-ancestors 'none'`,
  `base-uri 'self'`, `form-action 'self'`; `X-Content-Type-Options: nosniff`;
  `Referrer-Policy: same-origin`.
- **No inline scripts, no eval.** Do not use htmx's `hx-on` attributes (they need eval);
  set `htmx.config.allowEval = false` and put behaviour in `web/app.ts`.
- **Output escaping:** maud escapes by default; never use `PreEscaped` on user data.
- **Master bootstrap:** `facets set-password system` reads a password from the terminal (or
  stdin when not a TTY), requires at least 10 characters, and calls `auth_set_password` with
  `app.principal` set to `system_principal()`. Until that is done nobody can log in.
- **Users:** the master creates users on `/admin/users` (name plus initial password),
  resets passwords, deactivates users (`object_delete` on the principal) and manages groups.

---

## 9. Routes

HTML pages render the full layout; fragment routes (`/ui/…`) return partial HTML for htmx;
`/api/…` returns JSON for the grid. All except `/login`, `/healthz` and static assets require
a session: pages redirect to `/login`, fragments and API answer 401.

**Pages**

| Route | Content |
|---|---|
| `GET /login`, `POST /login`, `POST /logout` | login form and actions |
| `GET /` | redirect to the `home` space |
| `GET /s/{id}` | space page: title, children as a list with facet icon, state and last change; create actions |
| `GET /d/{id}` | document page |
| `GET /t/{id}` | table page |
| `GET /t/{id}/r/{row}` | row page (also used inside the side panel) |
| `GET /search?q=` | search results |
| `GET /trash` | deleted objects the user may restore |
| `GET /account` | change own password |
| `GET /admin/users`, `GET /admin/groups` | master only; 404 for everyone else |

**Fragments**

| Route | Purpose |
|---|---|
| `GET /ui/tree/{id}` | children of a node for the sidebar |
| `POST /ui/nodes` | create space, document or table under a container; answers with `HX-Redirect` |
| `POST /ui/nodes/{id}/rename`, `/move`, `/delete`, `/restore`, `/state` | node actions |
| `GET /ui/move/{id}` | move dialog with a tree picker |
| `GET /ui/share/{id}`, `POST /ui/share/{id}/restrict`, `/inherit`, `/grant` | share dialog |
| `GET /ui/activity/{id}` | activity list from `op` |
| `GET /ui/palette?q=` | quick-open results |
| `POST /ui/admin/…` | user and group management |

**JSON API**

| Route | Purpose |
|---|---|
| `GET /api/tables/{id}/schema` | columns (id, name, kind, target, primary flag), caller's rights, `incomplete` flag |
| `GET /api/tables/{id}/rows` | paged rows; sort and filter by column id; returns total count and relation titles |
| `GET /api/tables/{id}/rows/{row}` | one row (used after a live event) |
| `POST /api/tables/{id}/rows` | create a row |
| `PATCH /api/tables/{id}/rows/{row}` | update cells: `{ "<column id>": value }` |
| `DELETE /api/tables/{id}/rows/{row}` | delete a row |
| `POST /api/tables/{id}/columns`, `PATCH /api/columns/{col}`, `DELETE /api/columns/{col}` | add, rename, drop |
| `GET /api/tables/{id}/lookup?column=&q=` | candidate rows for a relation cell |

**Real time and operations**

| Route | Purpose |
|---|---|
| `GET /events?scope=<uuid>&scope=…` | Server-Sent Events (section 11) |
| `GET /ws/rt/{object_id}/{column_id}` | collaborative editing of one rich-text value (section 10) |
| `GET /healthz` | 200 when the database answers |
| `GET /static/…` | embedded assets with content-hashed names and long cache lifetime |

Filters supported by the rows endpoint, per kind: text `contains`, `equals`, `is empty`;
numbers and dates `=`, `<`, `>`, `between`; boolean `is`; relation `is`. A global `q`
parameter matches any text column with `ilike`.

---

## 10. Collaborative rich text

One mechanism serves `document.body` and every `richtext` column of every table row. The key
is (object id, column id), the same key as `richtext_state`.

### Browser (`web/editor.ts`)

- Tiptap editor with: paragraphs, headings 1 to 3, bold, italic, strike, inline code, links,
  bullet, ordered and task lists, blockquote, code block, horizontal rule, hard break,
  placeholder, typed shortcuts (`# `, `- `, `1. `, `[] `, `> `, ``` ``` ```, `---`).
- The Yjs collaboration extension bound to a `Y.Doc`, fragment name `default`. Disable
  Tiptap's own undo history; use the collaboration undo manager.
- The current collaboration cursor (caret) extension, showing each user's name and a colour
  derived from their id.
- `y-websocket`'s `WebsocketProvider` pointed at `/ws/rt/{object}/{column}`.
- A slash menu (`/` at the start of a block or after a space) listing the block types with
  icon, name and hint, filterable by typing, operable with arrow keys and Enter.
- A bubble menu on text selection: bold, italic, strike, code, link, turn-into.
- Read-only mode (`editable: false`, no menus) when the page says the user lacks write.
- A small sync indicator: "Saving…", "Saved", "Offline, reconnecting…".

### Server (`src/collab/`)

- **Rooms:** an in-memory map from (object, column) to a room holding a `yrs` document, the
  awareness state, a broadcast channel and the id of the last principal who changed it.
- **Opening a room** (first connection): load `richtext_state.state` and apply it as a Yjs
  update (v1 encoding). If there is no state but the plain-text projection is not empty (the
  seeded "Welcome" document, or any document created with a body), build the initial content
  on the server, inside the room lock: one `paragraph` element with a text node per line, in
  the XML fragment `default`. Do this on the server, never in the browser, or two users
  opening the page together would insert it twice.
- **Connection:** authenticate by session cookie on upgrade; check the Origin; compute
  `my_rights(object)`. No read right: refuse with 404. Read without write: the connection
  receives updates but every update it sends is dropped.
- **Protocol:** the standard y-websocket messages. Sync: on connect send sync step 1 with the
  server's state vector; answer a client's step 1 with step 2; apply step 2 and update
  messages and broadcast them to the other connections. Awareness: apply and broadcast;
  remove a connection's awareness state when it closes. Use the sync protocol types that
  `yrs` ships; read its documentation for the exact module and encoding functions.
- **Persistence:** 2 seconds after the last change, and when the last connection closes,
  encode the full document state as one update and call
  `richtext_save(object, column, state, text)` in a transaction whose principal is the last
  writer. If that call is refused (rights were withdrawn meanwhile), drop the pending change,
  reload the room from the database and tell the clients to resync.
- **Projection (`text`):** walk the fragment and emit the text content, one line per block,
  list items prefixed with `- `. This is what search and table cells show.
- **Closing a room:** after the final save, when no connection remains.
- **Shutdown:** on SIGTERM save every dirty room before exiting.

The application runs as a **single process**. Rooms live in memory; a second instance would
split them. State this in the README.

### Document page specifics

- The title is a separate single-line field above the editor, saved to `document.title` by a
  debounced request (not collaborative; last writer wins). Other viewers receive the change
  through a live event and update the title and the sidebar entry.
- Presence avatars of the connected users appear in the top bar, from the awareness state.

---

## 11. Tables and live updates

### Grid (`web/grid.ts`)

- Tabulator configured for remote pagination, sorting and filtering against the rows
  endpoint. Read Tabulator's documentation for the current option names.
- Column types map to editors and formatters:

  | Kind | Display | Editor |
  |---|---|---|
  | `text` | text | text input |
  | `integer`, `numeric` | right-aligned number | number input |
  | `boolean` | checkbox | toggle |
  | `date`, `timestamp` | localised date | date or date-time input |
  | `relation` | chip with the target row's title; "No access" chip when unreadable | searchable list fed by the lookup endpoint |
  | `richtext` | first line of the projection, muted | not editable in the grid; opens the row page |

- Editing a cell sends a PATCH immediately, shows the new value optimistically and reverts
  with a toast if the server refuses.
- A "+ New" row at the bottom and a "New" button create a row and focus its primary cell.
- The primary cell shows an "Open" control on hover that opens the row in a side panel
  (560 px, from the right); the panel has an "Open as page" control.
- Column header menu: rename, sort ascending/descending, hide, delete (not for the primary
  column). A column's kind cannot be changed after creation. A "+" at the right adds a column: name, kind, and for
  relations the target table (searchable).
- Schema controls appear only when the caller's rights include admin (8); editing controls
  only with write (4). Without write the grid is read-only.
- When `incomplete` is true, show a chip in the table header and next to every row count:
  "May be incomplete: parts of this table are not visible to you". Never show a number of
  hidden rows, and never compute the flag per filter; it comes from `scope_incomplete`.
- Column widths, order and hidden columns are remembered per user and table in
  `localStorage`.

### Row page

Title (the primary column, large), then the other columns as a property list with inline
editors, then each `richtext` column as a labelled collaborative editor (section 10). Top bar
as for documents, including Share: a row can be restricted like anything else.

### Live updates

- The database emits `NOTIFY op, '<object_id> <container_id>'` once per changed object and
  transaction (data changes, and schema changes of a table with the table as the object).
- The server keeps **one** dedicated listening connection (sqlx's listener, with automatic
  reconnect) and fans notifications out to SSE subscribers.
- `GET /events?scope=…` accepts up to 50 scope ids. At subscribe time each scope is checked
  with `my_rights(scope) & 1`; unreadable scopes are dropped silently. A subscriber receives
  `{"object": "...", "container": "..."}` when the object or the container is one of its
  scopes. Send a comment line every 25 seconds as keep-alive. Close the stream after
  10 minutes so the browser reconnects and rights are re-checked.
- Events carry ids only. The browser refetches what changed through the normal, RLS-checked
  endpoints. A refetch that returns 404 means "remove it from the view".
- What subscribes to what:

  | Page | Scopes | On event |
  |---|---|---|
  | Table | the table | row id: refetch the row and update, add or remove it; the table id itself: reload the schema |
  | Document, row page | the object and its container | refetch title and state; rich text arrives over the WebSocket |
  | Space | the space | refresh the children list |
  | Sidebar | every expanded container (cap 50) | refresh that container's children |

---

## 12. User interface

The interface must feel like a finished product in the class of Notion and Confluence: calm,
dense enough for work, fast, keyboard-friendly. Take their interaction model as the
reference. Do not copy their logos, names, illustrations or icons.

### Layout

```
+----------------+-------------------------------------------------------------+
| Facets      «  |  Home / Projects / Roadmap        (AB)(CD)  Draft v  Share ⋯ |
| Search   Ctrl K|-------------------------------------------------------------|
|                |                                                             |
| v Home         |              Roadmap                                        |
|   > Projects   |              Created by ada · edited 2 minutes ago          |
|     Roadmap    |                                                             |
|   Contacts     |              Type "/" for commands                          |
|   Companies    |                                                             |
|                |                                                             |
| Trash          |                                                             |
| (AB) ada     v |                                                             |
+----------------+-------------------------------------------------------------+
```

- **Sidebar**, 264 px, collapsible (button and `Ctrl/Cmd + \`), state kept in `localStorage`;
  below 900 px it becomes an overlay drawer.
  - Top: product name, collapse control, search trigger with the shortcut hint.
  - Tree: root spaces (except `Directory`) and their descendants. Each item: disclosure
    chevron (children load lazily), facet icon, title, and on hover a "+" (new document,
    table or space inside) and a "⋯" menu (rename, move, share, delete). The current page is
    highlighted and its ancestors are expanded on load. Tables do not expand.
  - Bottom: Trash, then the user menu (account, admin pages for the master, sign out).
- **Top bar**, 48 px: breadcrumb from `node_path` (middle items collapse to "…" when long),
  presence avatars, workflow state badge with a menu of the allowed transitions, Share
  button, "⋯" menu (activity, move, delete).
- **Content**: documents and row pages in a centred column of at most 760 px with generous
  top padding; tables use the full width with 48 px side padding.

### Design tokens (`web/styles/tokens.css`)

Define as CSS custom properties, light and dark. Dark follows `prefers-color-scheme` and can
be overridden by a toggle in the user menu (stored in `localStorage`, applied before first
paint to avoid a flash).

| Token | Light | Dark |
|---|---|---|
| `--bg` | `#ffffff` | `#191a1c` |
| `--bg-sidebar` | `#f6f7f8` | `#202124` |
| `--bg-hover` | `rgba(15, 23, 42, 0.05)` | `rgba(255, 255, 255, 0.06)` |
| `--bg-active` | `rgba(15, 23, 42, 0.09)` | `rgba(255, 255, 255, 0.10)` |
| `--text` | `#1f2328` | `#e6e7e9` |
| `--text-muted` | `#656d76` | `#9aa0a6` |
| `--border` | `#e4e6ea` | `#2f3136` |
| `--accent` | `#2563eb` | `#6b9cff` |
| `--danger` | `#c62828` | `#ef6b6b` |
| `--success` | `#1a7f37` | `#56c271` |
| `--warning-bg` | `#fff4d6` | `#3a3220` |

- Font: the system UI stack; monospace stack for code. No web fonts.
- Sizes: UI 14 px; document body 16 px with line height 1.65; page title 40 px / 700;
  headings 30, 24, 20 px. Spacing on a 4 px grid. Radius 6 px (4 px for small controls).
- Popovers, menus and dialogs: 1 px border, soft shadow, 120 ms fade/scale.
- Focus: a visible 2 px accent ring on every interactive element. Contrast at least WCAG AA.
- State badges: draft neutral, review amber, approved green (use the state's `category`:
  open, active, done).

### Components to build

Buttons (primary, subtle, danger, icon), inputs, select, menu, dialog, side panel, toast,
tooltip, avatar (initials on a colour derived from the id), badge, chip, empty state,
skeleton loader, tree, tabs. Build them once in `components.css` and the maud `views/`
module and reuse them everywhere, including the admin pages and the login page.

### Behaviour

- **Quick open:** `Ctrl/Cmd + K` opens a centred palette: type to search titles and document
  text, arrow keys to move, Enter to open, Esc to close. Empty query shows recently changed
  objects (from `op`).
- **Creating:** "+" in the sidebar or on a space page creates the object with the title
  "Untitled", navigates to it and focuses the title.
- **Renaming:** inline in the sidebar (Enter saves, Esc cancels) and through the page title.
- **Moving:** a dialog with a tree picker; invalid targets (itself, its descendants, tables)
  are disabled.
- **Deleting:** moves to Trash with an "Undo" toast for 8 seconds. Trash lists top-level
  deleted objects with deleter, time and a Restore action.
- **Share dialog:** shows where permissions come from ("Inherits from Home" with a link, or
  "Restricted"). Actions: "Restrict access" (override, then optionally stop inheriting), add
  a user or group by search, choose a level, remove. Levels: Can view = 1, Can edit = 7,
  Full access = 15. Inherited entries are listed but not editable here. Visible only with
  admin rights; others see a read-only summary of their own access.
- **Activity:** a side panel listing log entries for the object, newest first: who, what
  ("changed Title", "moved", "set state to review", "edited the text"), when.
- **Errors:** 403 becomes a toast "You don't have permission to do that"; 404 and 500 have
  styled pages inside the layout; network loss shows a persistent "Reconnecting…" bar.
- **Navigation** uses htmx boosting so the sidebar keeps its scroll position and expansion
  state, with proper URLs, titles and back/forward behaviour.
- **Empty states** everywhere something can be empty, with one clear action.
- **Loading:** skeletons for tree children and grid, never layout jumps.

### Visual review loop (mandatory)

After the end-to-end tests pass, capture screenshots of these screens in light and dark,
at 1440×900 and at 390×844: login, space page, document with content and two carets, slash
menu open, table with all column kinds, row side panel, share dialog, quick-open palette,
trash, admin users. Save them under `e2e/screenshots/`. **Open and inspect every screenshot**
and fix what a designer would flag: misalignment, uneven spacing, clipped or overflowing
text, unstyled native controls, low contrast, missing hover or focus states, default
Tabulator or Tiptap styling showing through. Repeat until two consecutive passes produce no
findings. Record the findings and fixes of each pass in `e2e/screenshots/REVIEW.md`.

---

## 13. Deployment

- **Configuration** (environment, documented in `.env.example`):
  `DATABASE_URL` (app role), `MIGRATE_DATABASE_URL` (owner role, optional at run time),
  `BIND_ADDR` (default `0.0.0.0:8080`), `PUBLIC_URL` (for example `https://facets.example.com`),
  `SESSION_TTL_DAYS` (default 14), `LOG_FORMAT` (`text` or `json`), `DB_MAX_CONNECTIONS`.
- **Binary:** static assets and migrations are embedded. `facets serve` handles SIGTERM
  gracefully: stop accepting, save dirty rooms, close streams, exit.
- **Logging:** `tracing` with a request id per request; no passwords, hashes, session tokens
  or document content in logs.
- **`deploy/Dockerfile`:** multi-stage: Node stage builds `static/dist`, Rust stage builds
  the release binary, final stage is a slim Debian image running as a non-root user with a
  `HEALTHCHECK` on `/healthz`.
- **`deploy/compose.yaml`:** `postgres:18` with a named volume and `init-db.sh` mounted into
  `docker-entrypoint-initdb.d`, plus the app; passwords from an `.env` file.
- **`deploy/Caddyfile.example`:** TLS termination and reverse proxy (WebSocket and SSE work
  through it without extra configuration; say so).
- **`deploy/facets.service`:** a systemd unit for running the binary without Docker.
- **`README.md`:** what Facets is; requirements; quick start with Compose (up, migrate,
  `set-password system`, open the browser); configuration reference; backup and restore with
  `pg_dump`/`pg_restore`; upgrade procedure; the single-instance constraint; development
  setup; how to run `scripts/verify.sh`.

---

## 14. Verification

### `scripts/verify.sh`

One script that proves the build. It stops at the first failure and prints `VERIFY OK` as its
last line only if every step passed. Steps:

1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `npm ci && npm run build` (type-check with `tsc --noEmit`, then bundle)
4. Create a fresh database from `TEST_ADMIN_URL` (a superuser connection) with the roles of
   section 5, run `facets migrate`, then
   `psql -v ON_ERROR_STOP=1 -f sql/99_smoke.sql` as the owner; expect `all checks passed`.
5. `cargo test` (unit and integration tests; they start the server on a free port against a
   fresh database).
6. `npm run e2e` (Playwright, Chromium, headless) against a freshly started server.
7. `docker build -f deploy/Dockerfile .` when Docker is available; otherwise print
   `DOCKER SKIPPED`.

`scripts/dev-db.sh` starts a PostgreSQL 18 container for development and tests. If Docker is
unavailable, use a locally installed PostgreSQL; if that is older than 18, the shim rule of
section 5 applies. If Chromium cannot be installed in the environment, step 6 may be skipped
with the line `E2E SKIPPED: <reason>`; everything else stays mandatory, and the final report
must say so plainly.

### Integration tests (Rust, `tests/`)

At least these, each against the HTTP surface:

- Login succeeds, fails with one message for wrong password and unknown user, and is rate
  limited; logout ends the session; an expired session redirects to `/login`.
- Unauthenticated: pages redirect, fragments and API return 401.
- A POST with a foreign `Origin` is refused.
- Security headers are present.
- Isolation: a user without rights gets 404 for a restricted document, does not see it in
  the tree, in search or in the palette.
- Nodes: create, rename, move (cycle refused with 422), delete, restore.
- Tables: schema; rows with paging, sorting and each filter type; cell update for every
  column kind and the resulting log entry; row create and delete; column add, rename, drop;
  a writer who is not the owner gets 403 on schema changes; relation lookup; the
  `incomplete` flag turns on when a row is restricted for the caller.
- Events: a change made by user A reaches user B's event stream within 2 seconds; a scope
  the user cannot read yields no events.
- Collaboration: two WebSocket clients (use `yrs` on the client side of the test) edit the
  same document and converge; the state and projection are in the database after the
  debounce; a read-only client's updates are not applied; after dropping the room and
  reconnecting, the content is intact; the seeded "Welcome" document opens with its text.
- Sharing: restrict, stop inheriting, grant to a user and to a group, remove; the caller
  keeps access after stopping inheritance; the master still sees everything.
- Workflow: allowed transition succeeds, illegal one returns 422.
- Admin: only the master reaches the admin routes; create user, reset password, deactivate
  (sessions end), group membership.

### End-to-end tests (Playwright, `e2e/`)

- Master logs in, creates two users, signs out.
- Two browser contexts as the two users open the same document, type at the same time, see
  each other's caret and text, reload and find the content.
- One user edits a table cell, adds a row and adds a column; the other sees each change
  without reloading.
- Sidebar: create a nested document, rename it inline, move it, delete it, undo.
- Share: user A restricts a page; it disappears for user B; the table's "may be incomplete"
  chip appears for user B when A restricts a row.
- Quick open finds a document by a word from its text.
- The screenshots of section 12.

---

## 15. Order of work

Work in this order; each phase ends with something that runs. Commit after each phase.

1. **Foundation:** repository, configuration, pool, migration runner, `init-db.sh`,
   `dev-db.sh`, test harness that creates a fresh database and runs the smoke test.
2. **Auth:** hashing, `set-password`, login, sessions, extractor with per-request
   transaction, CSRF and header middleware, rate limit, account page. Integration tests.
3. **Shell:** asset pipeline, tokens and components, layout, sidebar tree, breadcrumb, space
   page, node actions, trash, toasts and dialogs.
4. **Tables:** JSON API, grid island, row panel and page, live events (listener, SSE, client).
5. **Collaboration spike, then documents:** first prove in a test that a Tiptap document
   written by the browser binding is readable by `yrs` on the server (fragment `default`,
   projection correct, server-built initial content opens correctly in the editor). Then
   rooms, protocol, persistence, document page, row-page editors, presence.
6. **Sharing, workflow, activity, search and palette, admin pages.**
7. **Deployment artefacts and README.**
8. **Tests to full coverage of section 14, `verify.sh`, visual review loop.**

Do the spike in phase 5 before building UI on top of it. It is the one place where two
independently developed libraries must agree on a data format.

---

## 16. Definition of done

All of the following hold, and the evidence is shown in the conversation:

1. `scripts/verify.sh` was run from a clean checkout state and its complete output, ending
   in `VERIFY OK`, is printed.
2. Every item under "In scope" (section 1) is implemented and reachable in the UI.
3. Every test listed in section 14 exists and passes. If the end-to-end step was skipped,
   the reason is stated and the Rust collaboration and event tests pass.
4. The visual review loop of section 12 was carried out; `e2e/screenshots/REVIEW.md` shows
   two consecutive passes without findings.
5. `sql/01` to `sql/04` are byte-identical to the given files (`git diff` on them is empty);
   any database additions are in new numbered files with smoke checks.
6. `README.md` lets a new operator deploy with Compose by following it literally.
7. A final report lists: what was built, any deviation from this specification with its
   reason, anything skipped, and how to start the application.

Suggested goal condition for the session:

> The application specified in implementation.md is fully implemented; `scripts/verify.sh`
> has been run and its full output ending in `VERIFY OK` is shown in this conversation; the
> visual review in `e2e/screenshots/REVIEW.md` records two consecutive passes without
> findings; and a final report lists deviations and skipped items, or states that there are
> none.

---

## 17. Known traps

- `set_config(..., true)` is transaction-local. Outside an explicit transaction it is lost
  before the next statement, and every query then sees nothing.
- Reading `principal` needs a principal. Only `auth_lookup` works before login.
- RLS returns no rows instead of an error. An empty result usually means the principal is
  not set or lacks the right, not that the data is missing.
- Adding, renaming or dropping a column recreates the `v_row_<n>` view and changes the
  result shape of the table: no `select *`, no cached statements for these queries.
- `datatable_add_column` and friends run DDL and take a short exclusive lock on that table.
  Never call them inside a transaction that stays open.
- Notifications are delivered at commit. A test that listens and writes in one transaction
  never sees them.
- The log's `seq` order is not commit order. Do not build "give me everything after seq N"
  on it; the activity list orders by `ts` and that is enough here.
- `richtext_save` writes the projection through the facet table, which logs a
  `text_version` entry. Calling it on every keystroke floods the log; keep the debounce.
- The master sees and may do everything. Test permission behaviour with ordinary users.
- Soft-deleted principals keep their rows. Listing users filters `deleted_at is null`.
- Tabulator and Tiptap ship their own styles. Override them completely with the tokens;
  their defaults must not be visible anywhere.
