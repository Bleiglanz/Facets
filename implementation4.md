# Facets: implementation specification, part 4

Part 4 has one prerequisite step and six items.

- **Step 0, schema v2.** The database schema is replaced by a consolidated baseline. This is
  the last time the schema is broken on purpose; from then on migrations are append-only.
- **Items 1 to 6:** search, load test, tags, templates, event catch-up, refetch storms. The
  last two are conditional on what the load test shows.

Parts 1 to 3 stay in force. Where this file disagrees with them, this file wins. Where any
specification disagrees with the SQL in `sql/`, the SQL wins.

**Precondition:** part 3 is complete and `scripts/verify.sh` is green. Do not start on a red
tree. The unit tests of part 3 are what make step 0 safe.

---

## 0. Schema v2

### What is given

The directory `sql/` that comes with this file **replaces** the existing one:

```
sql/01_core.sql     the model every facet shares
sql/02_facets.sql   channel, message, ticket, file, view, notifications, workflows
sql/03_seed.sql     bootstrap data
sql/99_smoke.sql    the v1 checks plus seven new groups for v2 (numbered up to 48); rolls back
```

These files were built from the seven v1 migrations, loaded into an empty schema with the
role setup of `implementation.md` section 5, and run against the smoke test, which passes.
The test ran on PostgreSQL 16 with the `uuidv7()` shim, not on 18.

v2 is a **new baseline, not an upgrade path**. There is no migration from v1. Every existing
database, including the deployed test instance, is dropped and recreated. Say so in the
README and in the final report.

### What changed in the model

| # | Change | In the schema |
|---|---|---|
| 1 | Title and last change on the master row | `object.title`, `updated_at`, `updated_by`, kept current by the facet trigger from the column with role `title`. For a user table that is its first text column; dropping it promotes the next one |
| 2 | Manual order | `object.position` (new objects go last) and `object_reorder(obj, position)` |
| 3 | Relations are rows | A relation column has **no physical column**. Its values are rows in `edge` (kind `relation`, with `position`), written only by `relation_set(obj, column_id, targets uuid[])`. `column_def.multi` says one or many |
| 4 | Choice columns | Kind `choice`, options in `column_choice` (label, colour, position). A cell stores the option id. Functions `choice_add`, `choice_update`, `choice_remove` |
| 5 | File columns | Kind `file`: a list of files, stored like a relation to file objects |
| 6 | One creation path | `object_create(facet, container, acl, right)`; `object_insert_plain` is gone |
| 7 | One rights function | `can(obj, right)` holds the master and owner rules; `may_admin` is gone |
| 8 | Master shortcut | Policies test `is_master()` first, so the master's queries no longer build a list of every ACL |
| 9 | Partitions | The log by month; messages by month of their id (ids are time-ordered). `partitions_ensure(months)` creates them |
| 10 | Housekeeping | `object.deleted_by`; `workflow_state.position` from the start; seven files folded into three; no seeded admin user |

Consequences for existing tables:

- `ticket.assignee` no longer exists. The assignee is the relation column of the ticket facet
  with role `assignee`. Assignment notifications are sent by `relation_set`.
- `ticket.priority` is a choice id. The four priorities are seeded options of that column.
- The `node` view reads the master row only. Its first nine columns are unchanged; it gains
  `updated_at`, `updated_by` and `position`.
- `richtext_state` is read-only for the application role, as before.

### What the application must change

Work through this table. Each row is done when its tests pass.

| Area | Change |
|---|---|
| Migrations | The runner embeds the new files. Old `schema_migration` rows are meaningless; installs are fresh |
| Start-up | Call `partitions_ensure(3)` at start and once a day |
| Navigation | Sidebar, breadcrumbs, palette, space page and trash read `node` as it is now. Order siblings by `position`, then title. "Recently changed" reads `updated_at`, not the log |
| Reordering | Drag to reorder in the sidebar tree and within a board column, through `object_reorder` with the mean of the neighbours' positions. Table rows keep their sort; manual row order is out of scope |
| "Edited by" | The meta line under titles and the trash list use `updated_by`, `updated_at`, `deleted_by` |
| Relation cells | Read from `edge` (or the array columns of `v_row_<n>`), write with `relation_set`. The rows API returns and accepts arrays. The cell editor supports several values when `multi` is set, with chips that can be reordered and removed |
| Add-column dialog | Relation gets a "more than one" switch. New types "Select" (kind `choice`, with an options editor: add, rename, recolour, reorder, remove) and "File" (kind `file`). The old relation-to-file trick is removed |
| Choice cells | A dropdown of coloured chips; "empty" is allowed. A removed option that is in use is refused with the database's message |
| Views | The specification compiler learns the new kinds. Choice: `is`, `is not`, `is empty`; group-by and chart axis by choice, in option order with option colours. Relation: `contains any of`, `contains all of`, `is empty`; group-by only for single-valued relations. Sort by a choice uses option position |
| Boards | Can group by a choice column; dragging a card sets the choice |
| Tickets | Assignee through the relation column; priority as a choice with its colour. "My tickets" finds tickets through `edge` (target is the caller, column is the assignee column). The property list stays catalog-driven |
| Rights in code | Nothing calls `may_admin` or `object_insert_plain`. The UI keeps using `my_rights` |
| Unit tests | Extend the part-3 unit tests of the view compiler, the row query builder and cell parsing for choice, relation list and file |
| Smoke test | `sql/99_smoke.sql` as given; add checks for anything you add |

### Procedure

1. Replace `sql/` with the given directory. Commit this alone.
2. Recreate the development database and get the application to start.
3. Work through the table above, area by area, tests first.
4. Run `scripts/verify.sh`. Everything from parts 1 to 3 must pass again; tests that
   described v1 behaviour are rewritten for v2, not deleted.
5. Add to `CLAUDE.md`, replacing the old rule about `sql/01` to `sql/04`:
   "Schema v2 is the baseline as of *today's date*. `sql/01_core.sql`, `sql/02_facets.sql`
   and `sql/03_seed.sql` are never edited again. Database changes go into new files from
   `sql/04_…` on, each with checks in `sql/99_smoke.sql`."

From here on, every database change in this document is a new numbered migration.

---

## 1. Search

Today: PostgreSQL full text with the `simple` configuration. No word forms, no typo
tolerance, no matching while typing, titles not ranked above body text.

The SQL in this section is a specification; it has not been run.

### Database (`sql/04_search.sql`)

- `create extension if not exists pg_trgm`. It is a trusted extension, so the database owner
  can create it; if the environment refuses, `deploy/init-db.sh` creates it as superuser.
- **Titles:** a trigram GIN index on `object.title`. One index serves every facet.
- **Body text:** on `document`, `ticket` and `message`, a stored generated column `fts` of
  type `tsvector` that concatenates the German and the English analysis of the text, with a
  GIN index. For documents and tickets the title is included with weight A and the body with
  weight B. Drop the three `simple` indexes.
- Content is German and English mixed, so both configurations are always applied. The query
  side does the same: the German and the English `websearch_to_tsquery` of the input,
  combined with OR.

### Query

One search function in Rust, used by the palette and the search page:

1. **Title matches:** `title ilike '%' || q || '%'` or trigram word similarity above a
   threshold, ranked by similarity, exact prefix first.
2. **Body matches:** `fts @@ query`, ranked with `ts_rank_cd`, with a highlighted excerpt
   from `ts_headline`.
3. Merge: title matches first, then body matches, without duplicates, at most 50.
4. Inputs shorter than three characters use prefix matching on titles only.
5. Everything runs under the caller's rights, with `deleted_at is null`, as before. The type
   filter stays.

### Tests

- Unit: query building for one word, several words, quoted phrase, characters with meaning
  in tsquery syntax, very long input.
- Integration, against seeded German and English text: a plural finds the singular in both
  languages; an umlaut form finds its base word; one wrong letter in a title still finds it;
  typing the first four letters of a title finds it; a title match ranks above a body match;
  a restricted document is not found by another user; a deleted one is not found.
- Performance: with 50,000 generated documents, a palette query answers in under 100 ms at
  the 95th percentile on the development machine. Record the measured value.

---

## 2. Load test

The capacity figures so far are estimates. This item replaces them with measurements and
decides items 5 and 6.

### Tool

A Rust binary in the same repository (`tools/loadtest`), using the HTTP, SSE and WebSocket
clients already in the dependency tree. No external load-testing product.

### Data set

Created by the tool through the application's own functions: N users; 20 spaces; 50
channels, one of them with every user as reader; one table with 100,000 rows and ten
columns, 2 % of rows restricted to a single user; one dashboard document with ten embedded
charts on that table; 5,000 documents; 20,000 tickets.

### Scenario

Each simulated user signs in, holds one event stream, and loops with think times: open
pages (40 %), read and post in channels (25 %), edit table cells (15 %), open the dashboard
(5 %), type in a shared document over the WebSocket (10 %), search (5 %). One step posts
into the large channel at one message per second.

Steps: 100, 250, 500, 1,000 and 2,000 concurrent users, five minutes each after warm-up.

### Measurements

Per step: p50, p95 and p99 per request class; error rate; time from a write to its arrival
on other users' event streams (p95); time for a posted message to be visible to a subscriber
after refetch; pool wait time; PostgreSQL active and waiting sessions; process memory and
CPU. Also one fault run at 250 users: the listening connection is terminated on the server
side every 30 seconds, and the tool counts events that never arrived.

### Output

`docs/loadtest.md`: the machine, the numbers per step as a table, and the first limit
reached with its cause. The load test never fails the build.

### Decisions it makes

| Finding | Consequence |
|---|---|
| The fault run loses any event | Item 5 is built |
| At 500 users or fewer, message visibility p95 exceeds 1 s, or posting into the large channel pushes page p95 above 1 s | Item 6 is built |
| Neither | The item is skipped, and the report says so with the numbers |

---

## 3. Tags

A tag is a label that applies to anything: documents, tickets, table rows, messages, files,
channels. One tag page lists everything that carries it, across facets.

The SQL here is a specification; it has not been run.

### Database (`sql/05_tags.sql`)

- Facet `tag`: table `tag (object_id, name, color)`, registered like the other system
  facets with `name` as title. A tag lives in a space; its name is unique within that space
  (case-insensitive). Reading the tag follows the space's permissions.
- A new edge kind `tag`: source is the tagged object, target is the tag, no source column.
  Extend the check constraint on `edge.kind`.
- `tag_create(container, name, color)`: write on the space.
- `tags_set(obj, tags uuid[])`: replaces the object's tags. Needs write on the object; for a
  message, its author. A tag the caller cannot read is refused when added and kept when
  already present, the same rule as `relation_set`. Logged as one `set` entry.
- Renaming and recolouring a tag is a direct update (it is a facet row); deleting goes
  through `object_delete` and removes its edges from view because the target is deleted.

### Application

- **On every object page and in the row panel:** a tag line under the title with chips and a
  picker (search, create on the fly in the current space with a colour).
- **Messages:** tags in the hover toolbar.
- **Tag page** `/g/{id}`: everything the caller can read that carries the tag, grouped by
  kind, newest change first, with the incomplete hint when the tag's space holds parts the
  caller cannot read.
- **Views:** a pseudo-column `tags` in the view specification: filter `has any of`, `has all
  of`, `has none`; shown as chips in grids.
- **Search:** typing `#name` in the palette lists tags, and a tag filter narrows results.
- **Space page:** a "Tags" tab listing the space's tags with counts.

### Tests

Unit: specification compiler for the three tag operators. Integration: create, apply to each
kind, permissions (a hidden tag stays hidden and survives another user's edit), uniqueness
per space, tag page under two users with different rights, deleting a tag. End-to-end: tag
a document, a ticket and a row, open the tag page, filter a board by tag.

---

## 4. Templates

A template is a blueprint: a document, a table with its columns, options and views, or a
whole space. Using one copies it.

The SQL here is a specification; it has not been run.

### Database (`sql/06_templates.sql`)

- **`object_copy(src, container, with_rows boolean)`** returns the new object. It is the
  core of this item and is also offered as "Duplicate" on documents, tables and spaces.
  - Document: title, body with a fork of the rich-text state, state reset to initial.
  - Table: a new table with the same columns (new column ids), options, title role and
    saved views (with column ids in their configuration remapped); rows only when asked.
  - Space: the space and, recursively, its documents, tables, channels (without messages)
    and views; tickets are not copied.
  - Relations between copied objects point to the copies; relations to objects outside the
    copied subtree are kept as they are. Permissions are not copied: the copy inherits from
    its new container. Needs read on the source and write on the container.
- Facet `template`: table `template (object_id, name, description, kind, source)`, where
  `source` is the blueprint object. Blueprints live in a root space `templates` registered in
  `core_ref`, readable by everyone, hidden from navigation like the other system spaces.
- `template_save(src, name, description)`: copies `src` into the templates space and
  registers it. Needs write on the source.
- `template_use(template, container)`: `object_copy` of the blueprint into the container.
- Deleting a template is `object_delete` by its creator or the master.

### Built-in templates

Shipped as JSON blueprints embedded in the binary and installed at first start by a small
importer that calls the public SQL functions as the master: **Project** (a space with a
channel, a ticket board and a wiki home page), **CRM** (Companies, Contacts and Deals with
relations, a choice column "Stage" and a board by stage), **Meeting notes**, **Decision
record**, **Inventory**. Installing is idempotent.

### Application

- "+" menus and the create bar get "From template…", opening a gallery with name,
  description, kind and a preview of the structure.
- "Save as template" and "Duplicate" in the "⋯" menu of documents, tables and spaces.
- A template page for editing name and description, and opening the blueprint itself for
  editing.

### Tests

Integration: copy each kind; remapping of relations, options and view configurations; the
copy is independent of the source afterwards (edit one, the other is unchanged); rights on
both ends; the five built-ins install once and produce working objects. End-to-end: create a
project from the template and use its board; save a table as template and create two tables
from it.

---

## 5. Event catch-up (only if the load test demands it)

Problem: events sent while a browser's stream is down, or while the server's listening
connection reconnects, are lost, and the page stays stale until the next event.

- The event hub numbers every event it sends and keeps the last 10,000 in memory. The
  number is sent as the SSE event id.
- On reconnect the browser sends the last id it saw (the standard `Last-Event-ID` header).
  The server replays what the subscriber's scopes would have received since then.
- If the id is older than the buffer, or the server has restarted (a start-up token is part
  of the id), the server sends a single `resync` event and the page refetches what it shows.
- When the listening connection to PostgreSQL was interrupted, the hub cannot know what it
  missed: it sends `resync` to every subscriber.
- Tests: unit tests for the buffer and the replay filter; an integration test that drops a
  stream, makes three changes and sees exactly those three on reconnect; one that kills the
  listening connection and sees `resync`.

## 6. Refetch storms (only if the load test demands it)

Problem: an event carries ids only, and every subscriber fetches the content. One message in
a channel with 500 readers online is 500 requests at once.

The rule that events carry no content stays, because rights may have changed since the
stream opened. Within that rule:

- **Coalesce in the browser:** events for one container are collected for 150 ms and fetched
  in a single request ("messages in this container after id X").
- **Jitter:** each client adds a random delay of up to 200 ms before fetching, so a burst is
  spread out.
- **Share the rendering:** the server caches the rendered HTML of a message by id and edit
  time. Rights are still checked per request; only the rendering is shared. Messages have
  container-level permissions, so one rendering is correct for every reader.
- Repeat the load test's large-channel step and record before and after.

---

## 7. Order of work

1. Step 0, schema v2, complete and green.
2. Item 1, search.
3. Item 2, load test, including the report and the two decisions.
4. Item 3, tags.
5. Item 4, templates.
6. Items 5 and 6, each built or explicitly skipped according to the report.
7. Full verification and the visual review of new and changed screens: reordering, select
   and multi-relation cells, options editor, tag picker and tag page, template gallery.

Commit after each area of step 0 and after each item.

## 8. Definition of done

1. `sql/` is the given v2 baseline, unedited; later changes are in files numbered from 04,
   each with smoke checks; `CLAUDE.md` carries the new rule with the date.
2. Every row of the table "What the application must change" is implemented and tested.
3. Items 1 to 4 are implemented with the tests listed for them.
4. `docs/loadtest.md` exists with measured numbers for every step it could run, the first
   limit and its cause, and the two decisions.
5. Items 5 and 6 are each implemented and tested, or skipped with the numbers that justify
   it.
6. Unit, integration and end-to-end suites of all parts pass; the coverage floor of part 3
   still holds.
7. `scripts/verify.sh` was run on the final tree and its complete output, ending in
   `VERIFY OK`, is shown in the conversation.
8. The README explains that v2 is a fresh install and how to recreate a database.
9. A final report lists what was built, the search timing, the load-test headline numbers,
   the decisions on items 5 and 6, and every deviation or skipped item.

Suggested goal condition:

> Read CLAUDE.md and implementation.md to implementation4.md. Implement implementation4.md
> completely, in the order of its section 7: schema v2 first, then search, load test, tags,
> templates, and items 5 and 6 as the load-test report decides. Done when every item of its
> section 8 holds, `scripts/verify.sh` has been run on the final tree and its full output
> ending in `VERIFY OK` is shown here, the headline table of docs/loadtest.md is shown here,
> and a final report lists the decisions on items 5 and 6 with their numbers and any
> deviation or skipped item.
