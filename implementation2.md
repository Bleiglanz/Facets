# Facets: implementation specification, part 2

Part 1 (`implementation.md`) produced a working application with spaces, documents and
tables. This part does two things:

- **Part A** fixes what a review of the running application found.
- **Part B** completes the product: chat, comments, tickets, files, saved views with boards,
  calendars and charts, mentions and embeds, notifications, and a workflow editor.

`implementation.md` stays in force. Everything it says about stack, database access,
security, UI quality and verification applies here too, unless this file says otherwise.
Where the two disagree, this file wins. Where either disagrees with the SQL in `sql/`, the
SQL wins.

Read both specifications and every file in `sql/` (including migrations added during part 1)
before writing code.

---

## 0. Before anything else

1. **Baseline.** Run `scripts/verify.sh` and record the result. Fix whatever fails before
   starting part A. Do not build on a red baseline.
2. **Update `CLAUDE.md`.** Make these four changes and no others:
   - Replace "Follow the order of work in `implementation.md` section 15." with
     "Follow the order of work in `implementation2.md` section 14."
   - Replace the sentence that names `implementation.md` as the specification with:
     "`implementation.md` and `implementation2.md` are the specification. Read both
     completely, and read every file in `sql/`, before writing code."
   - Replace "Stay inside the scope of section 1." (and the sentence after it) with:
     "Stay inside the scope of `implementation.md` section 1 as extended by
     `implementation2.md` section 4. Do not add features that are out of scope or unlisted."
   - Replace the "Done" paragraph's reference with "`implementation2.md` section 15".
3. **Migrations.** `sql/01` to `sql/04` remain untouchable, and so does every migration
   already applied in part 1. New database work goes into new files numbered after the
   highest existing one, in the same style, each with checks added to `sql/99_smoke.sql`.

---

# Part A: fixes

## 1. Intermittent stalls (blocker)

### What was observed

A review in a real browser, signed in as the master, hit three stalls in about twenty minutes:

| # | Request | Waited | Context |
|---|---|---|---|
| 1 | `POST /api/tables/{id}/columns` (first column on a table created seconds earlier) | 33 s, then success | A second click during the wait took 25 s and returned 409; both finished at the same instant |
| 2 | `GET /trash`, then `GET /healthz` | about 30 s, then about 25 s | After visiting a table page, the quick-open palette and the two admin pages |
| 3 | `GET /d/{id}` | about 25 s | After about 15 s on a table page and a theme change |

Facts that constrain the cause:

- During stall 1, `/healthz` and a table schema request also got no answer within 6 s, so the
  whole server was affected, not one endpoint.
- Every stall ended by itself after 25 to 33 s, without an error.
- Stalls happened only while the server was otherwise quiet. During about four minutes with a
  request to `/healthz` every 1 to 5 s, every answer came in under 20 ms.
- These did **not** trigger a stall: opening and closing 12 event streams in a row; opening
  and leaving a document page; opening a table page for 16 s and leaving it (the last two
  while the probe was running).
- Not known: whether static assets were served during a stall.

### Candidate causes

None is confirmed. Treat them as a checklist, not as a diagnosis.

1. A long-lived handler (SSE or WebSocket) keeps a transaction open or a pooled connection
   checked out until it notices its client is gone, which for SSE is the next keep-alive.
2. A lock (mutex, or a bounded channel send while holding one) in the event hub or the room
   registry is held across an `.await` and released only when a dead subscriber is reaped.
3. A blocking call on the async runtime.
4. A database lock wait: DDL (`ALTER TABLE` on a `row_<n>` table, recreating its view) queued
   behind a transaction that touched the table and was never ended.
5. The pool: connections left "idle in transaction" by handlers that return without commit or
   rollback; or a pool too small for the long-lived handlers plus the listener.

### Required work

1. **Instrument first.** Before changing behaviour, add:
   - per-request logging of time spent waiting for a pool connection and total duration;
   - pool gauges (size, idle, waiting) logged when a wait exceeds 200 ms;
   - a watchdog task that sleeps 100 ms in a loop and logs when a wake-up is more than
     250 ms late (this exposes a blocked runtime);
   - when any request exceeds 1 s: a logged snapshot of
     `select pid, state, wait_event_type, wait_event, now() - xact_start, pg_blocking_pids(pid), left(query, 120) from pg_stat_activity where datname = current_database()`.
2. **Reproduce.** Write `tests/quiet_stall.rs` (and a Playwright twin) that replays the
   observed sequences with real idle gaps: sign in; open a document, type, leave; open a
   table page; stay 20 s; create a table and add a column at once; visit `/admin/users`,
   `/admin/groups`, `/trash`; wait 70 s with nothing; open a document. Run the whole
   sequence five times. The test fails if any request takes longer than 1 s. Confirm that it
   fails on the current code before fixing; if it does not, extend the gaps and the mix until
   it does, and say in the final report how the stall was reproduced.
3. **Find and fix the actual cause** shown by the instrumentation. State the cause in the
   final report in one paragraph with the evidence.
4. **Audit regardless of the cause.** Whatever the culprit turns out to be, verify and fix
   all of these:
   - No handler holds a transaction or a pooled connection across an `.await` on anything
     but the database. SSE and WebSocket handlers take a connection per action and release
     it at once.
   - Every transaction ends with an explicit `commit` or `rollback` before the connection
     goes back to the pool, including read-only ones and every early-return and error path.
   - No lock is held across an `.await`. Fan-out to subscribers uses non-blocking sends and
     drops subscribers whose queue is full.
   - Hashing and file I/O run in `spawn_blocking`.
   - Schema-changing calls (`datatable_add_column`, `facet_rename_column`,
     `facet_drop_column`, `datatable_create`) run in their own short transaction on a
     connection that has not read the affected table in that transaction.
5. **Safety nets**, set by `deploy/init-db.sh` and in the test setup:
   `alter role facets_app set idle_in_transaction_session_timeout = '15s'`,
   `alter role facets_app set lock_timeout = '5s'`. In the application: a pool acquire
   timeout of 5 s that answers 503 with a "busy, retry" toast instead of hanging; error
   mapping for SQLSTATE `55P03` (lock not available) to 503.
6. **Keep the regression test** in `scripts/verify.sh`.

## 2. Smaller defects

| # | Defect | Required behaviour |
|---|---|---|
| 1 | The add-column dialog shows no busy state; a second click sends the request again and yields a 409 | Every submitting control is disabled and shows progress while its request is pending. Apply this everywhere, not only here. A 409 is shown as an inline error on the field |
| 2 | The column count under a table title is not updated after adding or dropping a column, and reads "1 columns" | Updated with the schema reload; correct singular and plural everywhere counts are shown |
| 3 | After "Restrict access" the share dialog says "Nobody has access yet" | List the caller (marked "you") and say that the workspace administrator always has access. Never claim nobody has access |
| 4 | Date and date-time cells use the browser's native control | A date picker built from the design tokens, with keyboard entry |
| 5 | Tab from a text cell skips the checkbox column | Tab visits every editable cell; Space toggles a focused checkbox |

## 3. Untested in part 1

The review could not cover these with a single session. They must be proven by tests in this
part, and fixed if they fail:

- Two users in one document: both carets visible, text converges, survives reload.
- A table change by one user appears for another without reload: cell, new row, new column.
- Permission behaviour as an ordinary user: restricted pages invisible in tree, search and
  palette; the "may be incomplete" chip appears when a row is restricted.
- Relation columns, every filter type, column rename and drop, move, delete and restore.

---

# Part B: the full product

## 4. Scope

### Added in this part

- **Chat:** channels in spaces, direct messages, threads, edit and delete of own messages,
  unread tracking.
- **Comments:** a comment thread on every document, ticket, table row and file.
- **Tickets:** numbered work items with assignee, priority, due date, collaborative
  description, workflow, comments; board, list and calendar; "My tickets".
- **Files:** uploads attached to any object, images in rich text, file columns in tables.
- **Views:** saved, named views on tables and on a space's tickets: grid, board, calendar,
  chart. Views can be embedded in documents, which makes a document a dashboard.
- **Mentions and links:** `@` to mention people and link to pages, tables, tickets and
  channels; a "Linked from" list on every object.
- **Make an X from this:** create a ticket or document from a message, a document from a
  ticket, a ticket from a document or table row, with a link back to the origin.
- **Notifications:** an inbox for mentions, assignments, replies and ticket state changes,
  live.
- **Workflows:** an editor for workflows, default workflow per facet or table, override per
  space.
- **Sharing level "Can comment".**

### Still out of scope

Reactions, typing indicators, presence outside the editor, calls, inline (anchored) comments,
e-mail and push notifications, public links, SSO, multi-tenancy, multi-instance operation,
page version history, formulas, rollups and lookups in tables, cross-table joins and raw SQL
in views, pivot tables, automations, sprints, time tracking, Gantt charts, import and export,
internationalisation, multiple files per cell, garbage collection of stored files,
partitioning of the message table.

## 5. Data model additions

Add the following as new migrations. This section is **normative for names, columns, rights
and behaviour**; it has not been run. Write it in the style of the existing files, make it
load, and add smoke checks for every rule stated here.

### 5.1 New facets

Register each in `facet_def` (`is_system = true`), register its logged columns in
`column_def` with the roles shown, and call `facet_secure`.

```sql
create table channel (
  object_id uuid primary key references object,
  name      text not null,
  topic     text not null default '',
  is_direct boolean not null default false
);

create table message (
  object_id uuid primary key references object,
  content   jsonb not null,          -- rich text as editor JSON, validated by the server
  body      text  not null,          -- plain-text projection, computed by the server
  edited_at timestamptz
);

create sequence ticket_number;
create table ticket (
  object_id   uuid primary key references object,
  number      bigint not null unique default nextval('ticket_number'),
  title       text not null,
  description text not null default '',     -- projection of the rich text
  assignee    uuid references principal,
  priority    text not null default 'normal'
              check (priority in ('low', 'normal', 'high', 'urgent')),
  due         date
);

create table file (
  object_id  uuid primary key references object,
  name       text   not null,
  media_type text   not null,
  size       bigint not null check (size >= 0),
  sha256     bytea  not null
);

create table saved_view (                   -- facet name: "view"
  object_id    uuid primary key references object,
  name         text not null,
  source       uuid not null references object,     -- a datatable, or a space for tickets
  source_facet int  not null references facet_def,  -- the row facet, or the ticket facet
  renderer     text not null check (renderer in ('grid', 'board', 'calendar', 'chart')),
  config       jsonb not null default '{}'
);
```

| Facet | Container | Columns in `column_def` (kind, role) | Direct update by the app role |
|---|---|---|---|
| `channel` | a space | Name (text, title), Topic (text) | yes |
| `message` | a channel, or any object being commented on, or a message (thread reply) | none: messages are not logged per field | no |
| `ticket` | a space | Title (text, title), Description (richtext, body), Assignee (relation to the `principal` facet, assignee), Priority (text), Due (date, due) | yes, except `number` (immutable by trigger) and `description` (only through `richtext_save`) |
| `file` | the object it is attached to, or a space | Name (text, title) | no |
| `view` | its source | Name (text, title) | no |

Indexes: `object (container_id, id)` for paging messages; `ticket (assignee)`;
`file (sha256)`; full-text GIN indexes on `message.body` and on
`ticket.title || ' ' || ticket.description`, with the expression stated in a comment as in
`04_app.sql`.

Replace the `node` view (same columns, same order) so that its title also covers
`channel.name`, `ticket.title`, `file.name` and `saved_view.name`. Keep messages and table
rows out of it.

### 5.2 Rules for messages

- A message's rights are its container's. A message can never become an override point:
  reject an `acl` row whose `owner_object` is a message.
- Posting needs the **comment** right (2), not write. `object_create` demands write, so
  `message_post` inserts the master row itself: effective acl from the container, no
  workflow, creator from `actor()`, one `create` entry in `op`.
- Threads are one level deep: the container of a message may be a message only if that
  message's own container is not a message.
- The author may edit and delete their own messages; `may_admin` on the container may delete
  any. Edits set `edited_at` and write one `set` entry in `op` without payload.
- The server, not the browser, produces `body` and the mention list from `content`.

### 5.3 Other tables

```sql
create table notification (
  id           bigint generated always as identity primary key,
  principal_id uuid not null references principal,
  object_id    uuid not null references object,
  kind         text not null check (kind in ('mention', 'assigned', 'reply', 'state')),
  actor        uuid not null references principal,
  created_at   timestamptz not null default now(),
  read_at      timestamptz
);
create index notification_inbox on notification (principal_id, read_at, created_at desc);

create table read_marker (
  principal_id uuid not null references principal,
  container_id uuid not null references object,
  last_read_at timestamptz not null,
  primary key (principal_id, container_id)
);
```

Both have RLS restricting every operation to rows where `principal_id = app_principal()`.
The app role gets `select` and `update (read_at)` on `notification`, and `select`, `insert`,
`update` on `read_marker`. Notifications are inserted only by `security definer` code.

Add a `direct` entry to `core_ref`: a root space that holds direct-message channels. Nobody
has rights on the space itself; each channel in it is an override point that does not
inherit.

### 5.4 Functions

| Function | Purpose | Needs |
|---|---|---|
| `channel_create(container, name)` | create a channel | write on container |
| `dm_open(other)` | return the direct channel between the caller and `other`, creating it with rights 7 for exactly those two | a user |
| `message_post(container, content, body, mentions uuid[])` | post a message, comment or reply; sets mention edges; creates notifications | comment on container |
| `message_edit(obj, content, body, mentions uuid[])` | edit | author |
| `message_delete(obj)` | soft-delete with replies | author, or `may_admin` on the container |
| `ticket_create(container, title)` | create a ticket in the initial state of its workflow | write on container |
| `file_create(container, name, media_type, size, sha256)` | register an uploaded file | write on container; comment suffices when the container is the caller's own message |
| `view_create(container, name, source, source_facet, renderer, config)` | create a saved view | write on container, read on source |
| `view_update(obj, name, renderer, config)` | change a saved view | write |
| `richtext_save_refs(obj, column_id, state, text, mentions uuid[], embeds uuid[])` | `richtext_save`, then replace the `mention` and `embed` edges of that column | write |
| `object_derive(src, target_facet, container)` | "make an X from this"; returns the new object | read on src, write on container |
| `workflow_save(definition jsonb)` | create or change a workflow: name, states, transitions | master |
| `facet_set_workflow(facet, workflow)` | default workflow of a facet or user table; null removes it | master for system facets; owner or admin for tables |
| `container_workflow_set(container, facet, workflow)` | override in a space; null removes it | owner or admin on container |

Behaviour to implement and smoke-test:

- **Edges.** Mentions and embeds are stored in `edge` with `src_column` set, for rich-text
  columns and for messages (`src_column` null). A target the writer cannot read is skipped
  silently. `Assignee` being a relation column, the existing trigger already maintains its
  edge.
- **`object_derive`.** Supported: message to ticket, message to document, document to ticket,
  ticket to document, table row to ticket. The title comes from the source's title, primary
  column, or first line. If the source has a rich-text body with stored CRDT state, copy the
  state and the projection (a fork, not a share); from a message, copy the projection only.
  Insert a `derived` edge from the new object to the source. The source is left untouched.
- **Notifications.** Never notify the actor. Never notify someone who cannot read the object.
  - `mention`: a mention edge to a user appears (a group mention notifies its members).
  - `reply`: a comment or thread reply is posted; notify the creator of the commented object
    and the authors of earlier messages in the same thread. Top-level channel messages do
    not notify; unread markers cover them.
  - `assigned`: `ticket.assignee` changes; notify the new assignee.
  - `state`: a ticket's state changes; notify its creator and its assignee.
  - Each insert also sends `pg_notify('op', '<principal_id> ')` so the inbox updates live.
- **Workflows.** `workflow_save` may add states and replace transitions; it refuses to remove
  a state that any object is in. Because an object's workflow is fixed at creation, changing
  a default or an override affects only objects created afterwards. Say so in the UI.
- **Seed** a ticket workflow as the default of the `ticket` facet: states `open` (open,
  initial), `in progress` (active), `on hold` (active), `closed` (done); transitions
  open to in progress, open to closed, in progress to on hold, on hold to in progress,
  in progress to closed, closed to open.

## 6. Rights after this part

| Level in the share dialog | Bits | Allows |
|---|---|---|
| Can view | 1 | read |
| Can comment | 3 | read, post messages and comments, attach files to own messages |
| Can edit | 7 | all of the above, create, change, move, delete |
| Full access | 15 | all of the above, sharing, table schema, workflow override |

## 7. Chat and comments

### Server

- Message content is editor JSON with a **closed set of node types**: paragraph, text with
  bold, italic, strike, code and link marks, bullet and ordered lists, blockquote, code
  block, hard break, mention. The server validates incoming content against that set,
  rejects anything else with 422, limits size to 20 000 characters of text, and derives the
  plain-text `body` and the mention ids itself.
- Messages are rendered to HTML **on the server** from the validated JSON, through maud.
  Never inject message content as HTML built in the browser.
- Paging is by keyset on `object.id` (time-ordered): newest 50, then older on scroll.
- Routes: `GET /c/{id}` channel page; `GET /ui/messages/{container}?before=` page of
  messages; `POST /ui/messages/{container}`; `POST /ui/messages/{id}/edit`, `/delete`;
  `GET /ui/thread/{message}`; `POST /ui/read/{container}`; `GET /ui/unread` counts for the
  sidebar; `POST /ui/dm/{principal}`.

### Interface

- **Channel page:** header with `#name`, topic and member count; message list grouped by day
  and by author (consecutive messages within five minutes share one avatar and name); hover
  toolbar on each message (reply in thread, edit, delete, "Make a ticket", "Make a
  document", copy link); "edited" marker; a "New" divider at the first unread message;
  thread reply count under a message, opening the thread in the side panel.
- **Composer:** a small editor without collaboration, with the marks above, `@` mentions,
  attachments by button, paste and drop. Enter sends, Shift+Enter breaks the line, Up arrow
  in an empty composer edits the caller's last message.
- **Sidebar:** channels appear in the tree under their space with a `#` icon, bold with a
  count badge when unread. A "Direct messages" section lists the caller's direct channels by
  the other person's name, with a "+" to start one.
- **Live:** the channel page subscribes to the channel; a new, edited or deleted message is
  fetched and patched in place. The list stays pinned to the bottom unless the user has
  scrolled up, in which case a "New messages" pill appears.
- **Comments:** documents, tickets, row pages and files get a "Comments" section below the
  content, using the same message list and composer with the object as the container.
  A user with only the comment right can post there and cannot edit the object.

## 8. Tickets

- **Ticket page** `GET /k/{id}`: number (`T-123`) and title; a property list with state
  (badge with transition menu), assignee (user picker), priority, due date; description as a
  collaborative editor (same mechanism as documents, column `Description`); attachments;
  comments; "Linked from"; activity. Share works as on any object.
- **In a space:** the space page gains tabs: "Pages" (the existing list) and "Tickets". The
  Tickets tab shows the space's saved views as sub-tabs. Every space starts with two
  built-in, unsaved defaults: a board grouped by state and a grid of all tickets. "New
  ticket" creates one and opens it in the side panel.
- **Board:** one column per workflow state in workflow order, cards with number, title,
  assignee avatar, priority mark and due date. Dragging a card to another column calls
  `object_set_state`; a refused transition snaps the card back and shows the reason. Columns
  for transitions that are not allowed from the dragged card's state are dimmed while
  dragging.
- **My tickets** `GET /my/tickets`: tickets assigned to the caller across all spaces, grouped
  by state category (open, active, done), linked from the sidebar.
- Tickets do not appear in the sidebar tree.
- Master-added columns on tickets (`facet_add_column` on the ticket facet) show up as
  properties and as grid columns without further code. Build the ticket property list and
  the ticket grid from `column_def`, not from a hard-coded field list.

## 9. Files

- **Storage:** content-addressed files under `FILES_DIR`
  (`<FILES_DIR>/<first two hex digits>/<sha256>`). Upload streams to a temporary file while
  hashing and counting, enforces `MAX_UPLOAD_BYTES` (default 25 MB) during the stream, then
  renames into place and calls `file_create`. Identical content is stored once. Stored files
  are never deleted automatically.
- **Routes:** `POST /ui/files/{container}` (multipart); `GET /f/{id}` download;
  `GET /f/{id}/page` file page with preview, metadata and comments.
- **Serving, security-relevant:** check rights through RLS (404 otherwise). Always send
  `X-Content-Type-Options: nosniff` and a `Content-Security-Policy: default-src 'none'; sandbox`
  on file responses. Serve inline only PNG, JPEG, GIF and WebP, with the media type the
  server detected from the content, not the one the client claimed. Everything else,
  including SVG, HTML and PDF, is sent as `attachment`. The stored name is used only in
  `Content-Disposition`, correctly encoded.
- **In rich text:** an image node whose source is `/f/{id}`; insert by slash menu, paste and
  drop. The file's container is the object being edited.
- **In tables:** a column type "File" in the add-column dialog, implemented as a relation
  column targeting the `file` facet. The cell shows a chip with the name (and a thumbnail for
  images); the editor uploads or picks a file whose container is the row.
- **Attachments:** tickets, documents and messages list their attached files (objects of
  facet `file` contained in them).

## 10. Views, boards, calendars, charts

A view is a saved query plus a renderer. The query is a structured specification, never SQL
text from the user.

- **Row source:** the objects of facet `source_facet` whose container is `source`. For a
  table view that is the table's rows; for a ticket view, the tickets of a space. All
  renderers work on this abstraction, so tables and tickets share one implementation.
- **`config`:**

  ```json
  {
    "filters":  [{ "column": 17, "op": "contains", "value": "acme" }],
    "sorts":    [{ "column": 18, "dir": "desc" }],
    "columns":  [16, 17, 18],
    "group_by": "state",
    "date":     19,
    "chart":    { "type": "bar", "x": 17, "y": { "agg": "sum", "column": 20 }, "series": null }
  }
  ```

  Columns are `column_def` ids; the pseudo-columns `state`, `created_at` and `created_by` are
  also allowed. The server validates the whole structure against the source's catalog and
  compiles it to SQL with catalog identifiers and bound values, under the caller's rights.
- **Renderers:**
  - *Grid:* the existing grid, with the view's filters, sorts and visible columns.
  - *Board:* group by `state`, or by a text, boolean or relation column; drag changes the
    grouped value (state changes go through `object_set_state`).
  - *Calendar:* month grid by a date column, items draggable to another day, click opens the
    side panel.
  - *Chart:* bar, line, pie, and a single-number tile. `x` is a column or `state`; `y` is
    count, sum, average, minimum or maximum. Aggregation happens in SQL.
- **Honesty about hidden data:** every view, chart and number shows the "may be incomplete"
  chip when `scope_incomplete(source)` is true. Aggregates are computed under RLS and are
  never cached across users.
- **Interface:** views are tabs above a table and in a space's Tickets tab: a default grid
  that cannot be deleted, "+" to add a view (name, renderer), per-view filter, sort and
  settings, "Save" when the working state differs from the stored one. A table with a
  workflow gets a state column and can be shown as a board.
- **Dashboards:** a rich-text block "Embedded view" (slash menu: pick a table or space, then
  a view) renders the view live inside a document, read-only, with a link to the source. The
  embed is recorded as an `embed` edge. A viewer without rights on the source sees a "No
  access" placeholder. A document that contains only embeds is a dashboard; no separate
  facet exists for it.
- **Libraries:** Chart.js for charts and SortableJS for drag and drop are allowed (both
  MIT). The calendar is built in-house.
- Routes: `POST /api/views/query` (ad-hoc specification against a source, used while
  editing); `GET /api/views/{id}/data`; `POST /ui/views`, `/ui/views/{id}`.

## 11. Mentions, links, notifications, derived objects

- **`@` menu** in every rich-text editor and in the composer: people and groups first, then
  documents, tables, tickets, channels and files, searched by title. People become mention
  nodes; other objects become link chips showing icon and current title (resolved at render
  time, "No access" when unreadable).
- **Saving references:** the collaboration server extracts mention and embed ids from the
  document when it saves and calls `richtext_save_refs` instead of `richtext_save`.
- **"Linked from"** on every object page: objects with an edge to this one, grouped by kind
  (mentioned in, embedded in, related rows, made from this).
- **Make an X from this:** in the message hover toolbar and in the "⋯" menu of documents,
  tickets and rows. A dialog asks for the target space, creates the object with
  `object_derive`, opens it, and both sides show the link ("Made from …" / "Tickets made
  from this").
- **Inbox** `GET /inbox`: a bell in the sidebar with the unread count; list of notifications
  with actor, action, object title, excerpt and time; click opens the object and marks it
  read; "Mark all read". The page and the badge update live: every session subscribes to its
  own principal id as an event scope.

## 12. Workflows (master)

`GET /admin/workflows`: list of workflows and where each is used. An editor for one workflow:
name; ordered states with name, category (open, active, done) and the initial flag;
a transition matrix of checkboxes (from state, to state) with the required right per
transition. Saving calls `workflow_save`. A state in use cannot be removed and the dialog
says how many objects hold it.

Assignment: on the same page, the default workflow for documents, for tickets and for each
table; in a space's "⋯" menu, "Workflows in this space" sets overrides per facet. Both state
that the change applies to objects created from then on.

## 13. Other changes to the existing application

- **Search and palette** cover tickets (by number, title, description), messages (by text,
  opening the channel or thread at the message), channels and files (by name), with a type
  filter. Results respect RLS as before.
- **Sidebar:** above the tree, links for Inbox (with badge) and My tickets; below it, Direct
  messages; then Trash and the user menu. The `Directory` and `direct` spaces stay hidden.
- **Create menus** ("+" in the tree and on a space page) offer document, table, channel,
  ticket and space.
- **Share dialog:** the "Can comment" level; the wording fix from section 2.
- **Trash:** covers channels, tickets, files and views; messages are restored with their
  channel, not individually.
- **Activity:** readable entries for the new kinds ("posted a comment", "assigned to ada",
  "made a ticket from this").
- **Deployment:** `FILES_DIR` and `MAX_UPLOAD_BYTES` in the configuration; a named volume for
  files in the Compose file; the upload limit in the reverse-proxy example; backup and
  restore instructions cover the files directory together with the database.
- **Event scopes:** the cap per stream rises to 100 (expanded containers, visible channels,
  the caller's principal id). A principal id is accepted as a scope only when it is the
  caller's own; any other principal id is dropped, even though principals are readable,
  because its events reveal when that person is notified.

## 14. Order of work

Each phase ends green: its tests pass, `scripts/verify.sh` passes, and the work is committed.
Do not start a phase on a red tree.

1. **Baseline and `CLAUDE.md`** (section 0).
2. **Stalls** (section 1): instrument, reproduce, fix, audit, safety nets, regression test.
3. **Small defects and the untested part-1 behaviour** (sections 2 and 3), with the two-user
   end-to-end tests.
4. **Migrations** for section 5, complete, with smoke checks for every rule, before any
   application code that uses them.
5. **Comment right and messages:** `message_post` path, validation and server rendering,
   comments section on documents and row pages.
6. **Channels and direct messages:** channel page, composer, threads, unread markers, live
   updates, sidebar.
7. **Files:** storage, upload, secure serving, images in rich text, file columns,
   attachments.
8. **Tickets:** page, properties from the catalog, description editor, space tab, quick
   create, My tickets.
9. **Views:** query specification and compiler, grid view state, board, calendar, chart,
   view tabs; ticket board on the same code.
10. **Mentions, links, embeds:** `@` menu, reference extraction on save, "Linked from",
    embedded views in documents.
11. **Derived objects and notifications:** `object_derive` in the UI, inbox, live badge.
12. **Workflow editor and assignment.**
13. **Search, trash, activity, deployment changes.**
14. **Full verification and the visual review loop** over all new screens.

## 15. Verification and definition of done

### Additions to `scripts/verify.sh`

The quiet-stall regression test (section 1) joins the integration tests. Everything from
part 1 keeps running.

### Integration tests to add

- **Stall:** the scripted quiet-period scenario, five rounds, no request over 1 s.
- **Messages:** post needs comment and works without write; content with a disallowed node
  is rejected; `body` and mentions are derived by the server; thread depth is enforced;
  author-only edit; delete by author and by admin; a message cannot become an override
  point; keyset paging is stable while new messages arrive.
- **Direct messages:** `dm_open` returns the same channel for both sides; a third user gets
  404 for it and never sees it in the sidebar, search or event streams.
- **Unread:** counts rise for others and not for the author; marking read clears them.
- **Files:** size limit enforced during upload; identical content stored once; download
  rights; inline only for the four image types; an uploaded HTML and SVG file come back as
  attachments with the restrictive headers; a file whose claimed type is `image/png` but
  whose content is HTML is not served inline.
- **Tickets:** numbering is unique under concurrent creation; `number` cannot be changed;
  transitions follow the workflow; a master-added column appears in the schema and can be
  edited; assignee edge exists.
- **Views:** each filter operator, sort, group-by and aggregate against known data; an
  invalid specification (unknown column id, wrong operator for the kind) is rejected with
  422; aggregates differ between two users with different rights and the incomplete flag is
  set for the restricted one; identifiers from the request never reach SQL.
- **References:** saving a document with mentions and embeds creates exactly those edges and
  removes stale ones; unreadable targets are skipped.
- **Derive:** each supported pair; the copy of a document body is independent of the source
  afterwards; the `derived` edge exists; rights are enforced on both ends.
- **Notifications:** each kind is created for the right people and never for the actor or
  for someone without read access; they arrive on the event stream; other users' rows are
  invisible.
- **Workflows:** save, refusal to remove a state in use, default and override affect only new
  objects.

### End-to-end tests to add (two browser contexts)

- The three checks of section 3.
- Chat: A posts, B sees it live with an unread badge, replies in a thread, A is notified.
- A mention notifies; the inbox badge rises without reload; opening clears it.
- Comment-only user: can comment on a document, cannot edit it.
- Upload an image into a document; the other user sees it; a third user without rights gets
  404 for the file URL.
- Ticket: create, assign, drag across the board, illegal drag snaps back; the assignee is
  notified.
- A chart view on a table; embed it in a document; restrict a row for user B and see B's
  number differ with the "may be incomplete" chip.
- "Make a ticket" from a message; both sides show the link.
- Screenshots, light and dark, desktop and narrow, of: channel with thread open, composer
  with mention menu, direct message, document with comments and an embedded chart, ticket
  page, board, calendar, chart view, file page, inbox, workflow editor.

### Visual review loop

As in part 1 section 12, over the screens above plus one pass over the part-1 screens.
Append to `e2e/screenshots/REVIEW.md`.

### Definition of done

1. The stall is reproduced by a test, its cause is named with evidence, it is fixed, and the
   regression test passes.
2. Every defect in section 2 is fixed and every behaviour in section 3 is covered by a
   passing test.
3. Every item under "Added in this part" (section 4) is implemented and reachable in the UI.
4. Every test listed in this section exists and passes; part 1's tests still pass.
5. `scripts/verify.sh` was run on the final tree and its complete output, ending in
   `VERIFY OK`, is shown in the conversation.
6. The visual review records two consecutive passes without findings for the new screens.
7. No existing migration was edited; `git diff` on previously applied files in `sql/` is
   empty.
8. `README.md` covers the files directory, the new configuration and backup of both stores.
9. A final report lists what was built, the cause of the stall, every deviation with its
   reason, and anything skipped.

Suggested goal condition:

> Parts A and B of implementation2.md are fully implemented; the stall is reproduced by a
> test, explained and fixed; `scripts/verify.sh` has been run on the final tree and its full
> output ending in `VERIFY OK` is shown in this conversation; the visual review records two
> consecutive passes without findings for the new screens; and a final report names the
> cause of the stall and lists deviations and skipped items, or states that there are none.

## 16. Known traps

- **Messages bypass `object_create`.** Reuse its logic exactly (effective acl of the
  container, `actor()`, the `create` log entry), or live updates and rights will differ from
  every other object.
- **Never trust message JSON.** Validate on the server, render on the server. A mention node
  carries an id; the displayed name is looked up at render time under the viewer's rights.
- **Uploaded files are hostile.** The rules in section 9 are the minimum. A file served
  inline from the application's origin with a script in it is a full account takeover.
- **Tickets are catalog-driven.** A hard-coded list of ticket fields breaks the moment the
  master adds a column.
- **The `node` view is replaced, not edited in place.** Keep its column list identical, or
  every existing query against it breaks.
- **View specifications are user input.** Column ids are looked up in the catalog for the
  given source and rejected if foreign; operators are checked against the column kind.
- **Aggregates and RLS.** Run chart queries as the caller, in the request transaction.
  A cache keyed without the principal leaks.
- **Drag and drop** must never open a browser dialog; refusals are toasts.
- **Notifications fan out.** A group mention in a large group inserts many rows; do it in
  one statement.
- **Workflow changes are not retroactive**, and the database enforces it
  (`workflow_id is fixed at creation`). Do not try to migrate existing objects.
- **The direct-message space has no readers.** Code that lists "spaces I can see" must not
  assume a readable parent for every readable channel.
