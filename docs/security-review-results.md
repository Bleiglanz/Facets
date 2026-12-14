# Facets: security review results

Review of `main` at `bb83bf8` (schema v2, parts 1 to 4) against `docs/security-review.md`,
carried out on 13 December 2026.

**Result in one paragraph.** No SQL injection was found, no way to run script in another
user's browser, and no way to read the content of an object without the right to it through
a request. There are 19 findings. The most serious ones let a user keep or change access
they should not have: a password reset does not end sessions, a writer can change who reads
a page by moving it, and titles of restricted pages leak through mentions. Five findings let
a signed-in user, and one lets anyone, take the service down.

**State on 14 December 2026.** All 19 findings are fixed and the ten decisions marked
"change" are carried out; see "What was done" below. The findings are kept as they were
written, so "proposed fix" there is what was proposed at the time.

## How it was done

- Four reviewer agents that did not write the code each took sections of the checklist,
  each with its own database and server instance, and carried out the probes. Section 7 was
  checked by reading configuration, logs and headers on the deployed instance; nothing was
  changed there.
- Every finding below was then reproduced a second time by the coordinating session, on a
  fresh database where that was practical. The two that were not rerun say so.
- Probes that are cheap to repeat are now tests: the catalog probes in `sql/99_smoke.sql`,
  the others in `tests/security.rs`. While a finding was open its test was marked
  `#[ignore]`; with the fixes none is ignored any more.

## Result sheet

| Section | Pass | Fail | Needs a decision | Notes |
|---|---|---|---|---|
| 1 Database | 11 | 3 | 3 | Fails: 1.6 (in part), 1.15, 1.17. Decisions: 1.2, 1.7, 1.12 |
| 2 Login and sessions | 8 | 2 | 0 | Fails: 2.4, 2.6. `Secure` flag seen on a local instance with an https `PUBLIC_URL`, not on the deployed one |
| 3 Guards and headers | 6 | 4 | 0 | Fails: 3.3, 3.7, 3.9, 3.10 |
| 4 Rich text, messages, files | 7 | 5 | 0 | Fails: 4.3 to 4.7. Files (4.8 to 4.12) pass |
| 5 Request to SQL | 7 | 3 | 0 | Fails: 5.4, 5.7 (the same defect as 4.7), 5.10. No injection in about 55,000 hostile requests |
| 6 Live channels | 4 | 1 | 0 | Fail: 6.1 |
| 7 Deployment | 7 | 0 | 1 | Decision: 7.2. Container image not built or inspected |
| 8 Export | | | | Not applicable: no export exists |

## Findings

Ranked by the checklist's order of damage. "Test" names the test in `tests/security.rs`;
"script" names the reviewer's reproduction, which is kept outside the repository and listed
at the end.

### Acting as another user, keeping or changing access

**F1. A password reset by the master does not end the user's sessions (2.4).**
After a reset in `/admin/users` or with `facets set-password`, a session opened with the old
password still answers 200, and its event stream and editor socket stay open. Whoever signed
in with a leaked password keeps the account for as long as they use it. The user's own
password change, logout and deactivation end sessions correctly.
Cause: `src/routes/admin.rs` `reset_password` and `src/auth/mod.rs` `set_password_as_master`
do not delete sessions.
Proposed fix: delete the user's sessions and close their streams in both places
(application code).
Test: `a_password_reset_by_the_master_ends_the_users_sessions`.

**F2. A writer changes who can read other people's pages by moving them (1.15).**
`object_move` asks only for write on both ends, and the moved object takes the access list
of its new place. Two consequences, both reproduced:
- A writer creates a sub-space, restricts it to themselves and moves an administrator's page
  into it. The writer then has all rights; the administrator of the space cannot see the
  page or move it back. Only the master can.
- A writer of a restricted space moves a page to Home. Everyone then has write on it.

Cause: `sql/01_core.sql`, `object_move`.
Proposed fix, in a new `sql/07_…` file: a move that changes the effective access list of
the object needs the admin right on the object, not write.
Tests: `a_writer_cannot_take_a_page_away_by_moving_it`,
`a_writer_cannot_publish_a_page_by_moving_it`.

**F3. Titles of restricted objects leak through messages that mention them (4.7, 5.7).**
When someone who may read a restricted page mentions it in a message, the title is written
into the message's plain-text body. The message itself shows "No access" to others, but the
body is shown as the excerpt in search and in the palette, as the title of a message chip,
and in the inbox of people mentioned next to it. The restricted title also makes the
message findable by its words.
Cause: `src/model/content.rs` `body()` writes linked objects by title as the author saw
them; read by `src/model/search.rs`, `refs.rs`, `inbox.rs`, `tags.rs`.
Proposed fix: the stored body holds a neutral placeholder for mentions of objects (names of
people may stay), and existing bodies are rewritten once (application code plus a new SQL
file for the rewrite).
Test: `a_restricted_title_does_not_leak_through_a_message_that_mentions_it`.

**F4. A member removed from a group keeps receiving live edits of a document (4.5).**
A reader who has a document open through a group membership and is removed from the group
still received every edit for 25 seconds while a writer kept typing; the page already
answered 404 for them. Direct changes of rights close the socket at once.
Cause: `src/collab/mod.rs` re-reads rights only when the connection itself sends something
or a change is logged for the object; a membership change is neither.
Proposed fix: every connection re-checks its right on a timer (the 5 seconds that writers
already have), whatever it sends (application code).
No test: needs a raw collaboration client. Script: `sec-c/t45c.mjs`.

**F5. Presence and caret labels can be forged (4.4).**
A user with read only appears in another user's browser under any name ("walter is here",
a caret labelled "system (administrator)"), and can overwrite or remove other people's
presence entries. No content is changed.
Cause: `src/collab/protocol.rs` applies and relays awareness updates as sent.
Proposed fix: the server sets name, colour and person id from the session, ties each
awareness client id to its connection and drops entries for other ids (application code).
No test: needs a raw collaboration client. Script: `sec-c/t44.mjs`.

**F6. A reader can read the history of rights (1.17).**
`acl_list` needs the admin right, but the log table `op` gives every reader of an object
the same information: each grant with principal and rights, including past ones.
Cause: `acl_grant` and `acl_set_inherits` log into `op`; the policy `op_select` asks for
read only.
Proposed fix, in a new SQL file: log entries of kind `acl` are readable only with the admin
right.
Test: `a_reader_does_not_read_the_rights_history`.

**F7. Document content: two attributes are trusted by the browser (4.3).**
The server stores whatever a collaborator with write sends. In a real browser, as another
user, none of the hostile content executed or loaded anything: script, iframe, style and
image elements, event-handler attributes, `javascript:` and `data:` links were all dropped
by the editor's schema. Two things got through:
- A link's `target`, `rel` and `class` come from the document, so `noopener noreferrer`
  can be removed and a link can be dressed as an application button.
- An embed's id is put into a URL unchecked (`web/docrefs.ts`). With `../../f/<file id>`
  the browser fetched an uploaded file and showed its content as the embed's name and
  "Open" target.

Proposed fix: ids are accepted only as UUIDs before they reach a URL, and `target`/`rel`/
`class` of links are fixed values (browser code). Server-side validation of documents would
be a second layer; it is a larger piece of work and listed under decisions.
No test yet: a Playwright test is the right place. Scripts: `sec-c/t43_inject.mjs`,
`sec-c/t43_view.mjs`.

### Denial of service

**F8. Twenty idle connections stop the whole application (5.10).**
The request's database transaction is opened before the request body is read. Twenty
sockets that send only the headers of a POST with a valid session hold all pooled
connections; every other request, including `/healthz`, answers 503 for as long as they
stay open.
Cause: `src/auth/middleware.rs` begins the transaction before `next.run(req)`; there is no
read timeout. The upload route already avoids this with `db.pause()`.
Proposed fix: open the transaction lazily at first use, or read the body first, and add a
request read timeout (application code).
No test yet. Script: `sec-d/repro_slow_body_pool.py`.

**F9. The grid accepts any number of filters (5.4).**
`GET /api/tables/{id}/rows?filters=[…]` has no count limit; saved views are limited to 50.
With relation filters the cost grows quadratically: 800 filters took 7 to 10 seconds, 1,400
took 36 seconds on a table of 170 rows, and 24 such requests made the application answer
503 for about seven minutes.
Cause: `src/model/rowsql.rs` `parse_filters`.
Proposed fix: the same limit of 50 (application code).
Test: `the_grid_refuses_more_filters_than_a_view_may_have`.

**F10. A long username at login stays in memory for 15 minutes (3.9).**
Without a session: 400 login attempts with usernames of 1 MB took the process from 43 MB
to 461 MB. The deployed service is limited to 300 MB, so it would be killed and restarted,
and open documents with it. Reported by the reviewer; not rerun by the coordinator, the
cause was read in the code.
Cause: `src/routes/auth.rs` passes the username unbounded to the limiter, which keeps it as
a key.
Proposed fix: refuse usernames longer than a principal's name may be, before the limiter
(application code).

**F11. Documents have no size limit (4.6).**
A writer sent 60 MB of updates to one document; none was refused, 45 MB were stored, and
the server's memory went from about 72 MB to 554 MB. Every reader of the page then
downloads the whole text. Reported by the reviewer; not rerun by the coordinator. A code
search found no size check in `src/collab/`.
Proposed fix: a limit on the stored state (a few MB), checked when an update is applied
(application code).

**F12. The application role has no statement timeout (3.10).**
`show statement_timeout` is `0`, locally and on the deployed database; only the lock and
idle-in-transaction timeouts are set. A slow query holds a pooled connection until it ends,
which is what makes F9 last.
Proposed fix: `alter role facets_app set statement_timeout = '10s'` in `deploy/init-db.sh`,
`scripts/fresh-db.sh`, `scripts/dev-db.sh`, and once by hand on the deployed database.
Test: `the_application_role_has_a_statement_timeout`.

**F13. Any signed-in user can trash Home in the database (1.15).**
`object_delete` checks write on the top object only and knows no protected spaces. The
seed gives everyone write on Home, so `object_delete(home)` succeeds for any user and takes
pages along that the caller cannot read. The application refuses this for the built-in
spaces, but in Rust only (`src/model/nodes.rs`, `is_core`), which the project rules forbid
as the only guard. It is a soft delete and can be restored.
Proposed fix, in a new SQL file: `object_delete` refuses objects named in `core_ref`.
Whether deleting a container should also need write on everything inside it is a decision.
Test: `an_ordinary_user_cannot_delete_a_built_in_space_in_the_database`.

**F14. The login limit can be outrun and, from the same host, reset (2.6).**
- Forty parallel wrong passwords from one address got 22 to 38 answers where the limit is
  5, because a failure is recorded after hashing and the limit is checked before.
- A forged `X-Forwarded-For` gives a fresh limit when the request arrives from loopback.
  On the deployed instance nginx overwrites the header with the real address, so this part
  is not reachable from outside there. It is reachable wherever a proxy on the same host
  passes the client's header on.

Proposed fix: count an attempt before hashing; trust the header only when a trusted proxy
is configured (application code and one setting).
Test: `a_forged_forwarded_address_does_not_reset_the_login_limit`.

### Learning that something exists, and rule breaks

**F15. A stream on a container names its restricted children (6.1).**
Someone subscribed to a space they can read receives the id of every direct child that
changes, also of children they cannot read, live and in the catch-up replay. Ids contain
the creation time. Every route still answers 404 for those ids.
Cause: `src/hub.rs` delivers on a container match; rights are checked for the scope only.
Proposed fix: decide per event whether the receiver may read the object, or send container
events without the object id (application code).
Script: `sec-d/repro_container_scope.py`.

**F16. Five requests answer 403 where the rule is 404 (3.7).**
`POST /ui/derive/{id}`, `POST /ui/space-workflows/{id}`, `POST /ui/tags` (body `space`),
`POST /ui/derive/{message}` (body `container`), `POST /ui/templates/{id}/use` (body
`container`). The third and fourth answer differently for an unreadable space (403) and an
unknown id (422), so they tell the two apart. The other 70 routes with an id answer 404 in
all 648 probes.
Proposed fix: these routes check readability first, as the others do (application code).

**F17. `GET /inbox/{id}` changes state (3.3).**
It marks the caller's notification read. The code says this is deliberate. The cookie is
`SameSite=Lax`, so a link from another site can mark a notification read; nothing is
disclosed.
Proposed fix: either accept it, or mark as read on the target page with a POST.

**F18. Rights are checked late or not at all in four functions (1.6).**
- `acl_override` returns the access-list id of an existing override before any check, also
  with no principal set.
- `partitions_ensure(n)` has no check and runs DDL for any caller with any `n`.
- `object_move`, `channel_create`, `ticket_create`, `tag_create`, `object_set_state` and
  `row_create` raise their validation errors before the rights check, which tells an
  existing unreadable id from an unknown one.

Proposed fix, in a new SQL file: check first in these functions; `partitions_ensure`
limits `n` and needs a principal, or is called only by the master.

**F19. Rich text can be written without `richtext_save` (rule of CLAUDE.md).**
- `POST /api/tables/{id}/rows` with a rich-text cell writes the column directly
  (`src/model/rowsql.rs`, `new_row_values` does not refuse it; `update_sql` does).
- The database lets a writer run `update document set body = …`; `ticket` has a guard for
  this, `document` has none.

Proposed fix: refuse rich text at row creation (application code); a guard trigger on
`document` like `ticket_guard` (new SQL file).

## Decisions for the owner

These are not defects with one right answer. The owner decided each on 14 December 2026
(last column).

| # | Check | What is so | If changed | Decision |
|---|---|---|---|---|
| D1 | 1.2 | Every signed-in user reads `membership` (who is in which group), the whole column catalog (`column_def`, `column_choice`: names and options of tables they cannot read), and `schema_migration` | Row level security on the catalog through `facet_def.owner_object`; a policy on `membership` | Accept |
| D2 | 1.7 | Existence oracles: `object_within`, `workflow_for`, `in_templates`; an insert into `read_marker`; `saved_view.source` and `container_workflow` show ids of unreadable objects. Ids are uuidv7, so they also carry the creation time | Revoke the helpers from the application role or make them check read | Change |
| D3 | 1.12 | A writer who restricts a page they created to themselves keeps all rights after being removed from the space; the space's administrator cannot see or reclaim it, only the master. The plain case holds (test `a_creator_who_loses_write_loses_admin`) | The administrator of the enclosing space keeps the admin right on everything in it | Change |
| D4 | 1.15 | "Duplicate" and "Save as template" of a restricted page produce a copy that takes the rights of where it lands: a duplicate in Home is writable by everyone, a template is readable by everyone. Only someone who can read the page can do it, and what the copier cannot read is left out | The copy of an object with its own access list gets the same list; or the dialog warns | Change, i.e. warn |
| D5 | 2.7 | Password hashing has no concurrency cap: 100 parallel logins used about 1 GB, and unknown usernames are never limited | A semaphore around hashing | Change, use a semaphore |
| D6 | 6.1 | A stream's rights are checked when it opens. After a restriction the subscriber still gets change events (ids only) until the stream is renewed, at most 10 minutes | Re-check on delivery; goes with F15 | Change, recheck |
| D7 | 6.3 | The `hello` tick shows the hub's global event counter to every user: how much changes instance-wide, at 5 seconds resolution | A counter per stream | Accept |
| D8 | 6.4 | Streams are capped per session (3), sessions per user are not. 58 sessions held 120 streams at small cost | A cap per user | Accept |
| D9 | 3.6 | PostgreSQL messages of class 22 (bad input for a type) go to the client verbatim. They contained only the caller's own value and a type name | A fixed text | Accept |
| D10 | 4.11 | A multipart field not named `file` is read to the end before the 400, at any size. Nothing reaches disk or memory | Stop at the first field that is not expected | Change |
| D11 | 4.3 | Documents are not validated by the server; the editor's schema and the CSP are the only layers. They held in every probe | A server-side check of each update against the schema | Change |
| D12 | 7.2 | The owner connection string is in the environment of the running service on the server (and in `deploy/compose.yaml`), so the process that serves requests holds the owner's password. It is used at start only | Run `facets migrate` as a separate step and remove the variable from the service | Change |
| D13 | 7.6 | `cargo audit` and `npm audit` find no vulnerability. Warnings: `smallstr` is unmaintained; the pinned `serde` 1.0.229 is yanked. The audits are not part of `scripts/verify.sh` | `cargo update -p serde`; add both audits to `verify.sh` (needs the network) | Change, add both audits |
| D14 | 2.8 | `/account/password` accepts unlimited guesses of the current password (needs a session) | Count them in the login limiter | Change |

The four decisions the schema already made (section 1 of the checklist) were confirmed by
probe and need the owner's "still agreed": a reader sees the ids of link targets they
cannot read; the log is readable by whoever can read the object now, including old values;
the master reads everything, including direct messages; nothing is physically deleted
(functions do delete rows in `edge`, `acl_entry`, `column_choice` and
`container_workflow`).

## What was done

Fixed on 14 December 2026, on the branch `security-fixes`. Database changes are in
`sql/07_security.sql`, each with a check in `sql/99_smoke.sql` (checks 60 to 67).

| # | What holds now | Where | Test |
|---|---|---|---|
| F1 | A password set by the master, in the admin page or with `facets set-password`, ends the user's sessions and closes their streams and sockets (for the command line: at the server's next sweep, within a minute) | `src/routes/admin.rs`, `src/auth/mod.rs`, `src/server.rs` | `tests/security.rs` (two tests) |
| F2 | A move that changes who has rights on the object needs the admin right on it | `object_move` | smoke 61, `a_writer_cannot_take_a_page_away_by_moving_it` |
| F3 | A message's plain-text body names a linked object by what it is ("[document]"), never by title; existing bodies were rewritten by the migration | `src/model/content.rs`, `message_body` | smoke 67, `a_restricted_title_does_not_leak_…` |
| F4 | Every editing connection reads its rights again every 5 seconds, whatever it sends | `src/collab/mod.rs` | `tests/collab.rs` `a_reader_removed_from_a_group_stops_receiving_edits` |
| F5 | Presence is what the session says: the server sets name and person id, keeps only cursor and caret colour from the client, and lets nobody touch another connection's entry | `src/collab/protocol.rs` `own_presence` | `presence_names_come_from_the_session`, unit tests |
| F6 | Entries of the log about rights (`kind = 'acl'`) are readable only with the admin right | policy `op_select` | smoke 63, `a_reader_does_not_read_the_rights_history` |
| F7 | A link is rendered with fixed `target` and `rel` and without `class`; ids from a document reach an address only when they are ids | `web/editor-schema.ts`, `web/docrefs.ts`, `web/logic/links.ts` | `web/logic/links.test.ts` |
| F8 | The body of a request is read (2 MB, 10 seconds) before a database connection is taken | `src/auth/middleware.rs` | `idle_request_bodies_do_not_take_the_database_connections` |
| F9 | At most 50 filters per grid request | `src/model/rowsql.rs` | `the_grid_refuses_more_filters_than_a_view_may_have` |
| F10 | A username longer than 200 characters is refused before it is counted or looked up | `src/routes/auth.rs` | `an_overlong_username_is_refused_and_not_counted` |
| F11 | A document's state is limited to 4 MB; the update that would pass it is refused and its connection closed (code 4413), and a WebSocket message may not be larger than that | `src/collab/protocol.rs`, `src/routes/collab.rs`, `web/editor.ts` | `a_document_has_a_size_limit`, unit test |
| F12 | `statement_timeout = 10s` for `facets_app` | `deploy/init-db.sh`, `scripts/fresh-db.sh`, `scripts/dev-db.sh` | `the_application_role_has_a_statement_timeout` |
| F13 | `object_delete` refuses the built-in spaces, for everyone | `object_delete` | smoke 62, `an_ordinary_user_cannot_delete_a_built_in_space_…` |
| F14 | An attempt is counted before the password is hashed (checking and counting are one step); `X-Forwarded-For` is believed only with `TRUST_FORWARDED_FOR=true` | `src/auth/ratelimit.rs`, `src/auth/rules.rs`, `src/config.rs` | `parallel_wrong_passwords_…`, `a_forged_forwarded_address_…`, unit tests |
| F15 | A stream names an object only if its reader can read it now; a change of a hidden child is sent as a change of the container alone; see D6 | `src/hub.rs` `screen`, `src/routes/events.rs`, `web/grid.ts` | `tests/events.rs` `a_stream_sends_only_what_its_reader_may_read_now` |
| F16 | The five routes answer 404 for what the caller cannot see | `nodes::must_read` in the four route files | `requests_that_name_an_unreadable_object_answer_not_found` |
| F17 | `GET /inbox/{id}` only redirects; the page marks a notification read with `POST /ui/inbox/{id}/read` when its link is clicked | `src/routes/inbox.rs`, `web/unread.ts` | `tests/inbox.rs`, `e2e/17-inbox.spec.ts` |
| F18 | `object_move`, `object_delete`, `acl_override`, `object_set_state`, `channel_create`, `ticket_create`, `tag_create` and `row_create` check rights before they say anything else; `partitions_ensure` is for the master (the server calls it as the master) | `sql/07_security.sql` | smoke 64 |
| F19 | A trigger on `document` and every user table refuses a change of a rich-text column outside `richtext_save`; a new row cannot carry rich text | `richtext_guard`, `src/model/rowsql.rs` | smoke 65 and 6, unit test |
| D2 | `object_within` and `workflow_for` are no longer callable; `workflow_in` and `in_templates` check reading first; `read_marker`, `container_workflow` and `saved_view` show nothing about unreadable objects | `sql/07_security.sql` | smoke 66 |
| D3 | A restricted object keeps the administrators of the place above it. The share dialog says so | `acl_recompute`, `src/views/share.rs` | smoke 60, `a_creator_who_loses_write_loses_admin` |
| D4 | "Duplicate" asks first, and "Save as template" warns, when the object or something in it has an access list of its own | `src/routes/templates.rs`, `src/views/templates.rs` | `copying_something_restricted_warns_first` |
| D5 | At most four passwords are hashed at a time; the rest wait | `src/auth/password.rs` | covered by the login tests |
| D6 | Rights are read again for every event (the answer is kept for 3 seconds). A scope that is no longer readable gets one last event that names it alone and is then dropped | as F15 | as F15, unit test of `screen` |
| D10 | An upload stops with 400 at the first field that is not the file | `src/routes/files.rs` | `an_upload_with_another_field_is_refused_before_it_is_read` |
| D11 | After every writer's update the server takes out what the editor's schema does not allow (unknown node types, attributes, text formats), for all clients and in what is stored; stored documents are checked when they are opened | `src/collab/schema.rs` | `content_outside_the_editors_schema_is_removed_by_the_server`, unit tests |
| D12 | `facets serve` never migrates and warns when the owner's connection is in its environment; migrations are a step of their own (`facets migrate`, the `migrate` service in Compose, `facets-migrate.service`) | `src/main.rs`, `deploy/` | `src/config_tests.rs` |
| D13 | `serde` updated to 1.0.230; `cargo audit` and `npm audit` are step 10 of `scripts/verify.sh` | `Cargo.lock`, `scripts/verify.sh` | the step itself |
| D14 | Wrong guesses of the current password count in the login limiter | `src/routes/auth.rs` | `guesses_of_the_current_password_are_limited` |

D1, D7, D8 and D9 were accepted and nothing was changed for them.

### Limits of the fixes, and what they cost

- **D11** checks node types, attributes and text formats, not which node may be inside
  which. A misplaced node of a known type is harmless; the editor repairs it when the page
  is opened. The lists in `src/collab/schema.rs` repeat the editor's schema: a node type or
  attribute added to the editor must be added there, or the server removes it from every
  document.
- **F15/D6**: a change of something the reader of a stream cannot read is sent as "the
  container changed", without the object's id. It has to be sent: the object may be one
  the reader could see a moment ago, and their open listing or grid must drop it. So a
  reader of a space still learns when something hidden in it changes, but not what.
- **F4, F15**: each open editor asks the database for its rights every 5 seconds, and each
  stream once per event (at most every 3 seconds per object). That is one short query each.
- **F13**: whether deleting a container should also need write on everything inside it was
  not decided and is unchanged.
- **D14** shares its count with the login: six wrong guesses of the current password also
  stop logins of that user from that address for 15 minutes.
- **F12**: a statement that runs longer than 10 seconds is cancelled; the request answers
  with an error.
- **F17**: without JavaScript, following a notification no longer marks it read.
- **F8**: a request body larger than 2 MB (other than an upload) is answered 413, a body
  that takes longer than 10 seconds 408.

### To do by hand on an installation that exists

1. As a superuser, once: `alter role facets_app set statement_timeout = '10s';`
2. Behind a reverse proxy: `TRUST_FORWARDED_FOR=true` in the server's environment.
   Without it every login counts for the proxy's address.
3. Take `MIGRATE_DATABASE_URL` out of the server's environment and run `facets migrate`
   before the new server starts (for systemd: `/etc/facets/migrate.env` and
   `deploy/facets-migrate.service`).

## Every check

P = pass, F = fail, D = needs a decision.

### 1. Database

| # | | Evidence |
|---|---|---|
| 1.1 | P | Probe 1 empty; 78 functions pinned to `facets`, 9 (files 05, 06) to `facets, public`. Not probed: whether the application role's TEMP right lets it shadow names inside these functions |
| 1.2 | D | Probe 2 returns the expected list plus `schema_migration` and `column_choice`. See D1 |
| 1.3 | P | Direct writes behave as intended. The checklist's probe 3 misses column grants: `notification`, `tag`, `template` are writable too, all under row level security. The smoke check uses `has_any_column_privilege` |
| 1.4 | P | Probe 4 empty, also after creating tables |
| 1.5 | P | Probe 5 empty, also after `partitions_ensure(6)`; a direct select on a partition is denied |
| 1.6 | F | 77 callable functions (the checklist says 66; files 04 to 06 added 11). Each was read and its guard named. See F2, F13, F18 |
| 1.7 | D | See D2 |
| 1.8 | P | All 10 internal functions refuse the application role |
| 1.9 | P | Unset, empty and a non-principal uuid: all tables and views return nothing (test `without_a_principal_nothing_is_readable`). Still answering by design: `auth_lookup`, the catalog helpers, and the oracles of D2 and F18 |
| 1.10 | P | `object_id` is immutable; `object` is not writable |
| 1.11 | P | A withdrawn right fails the next statement of an open transaction |
| 1.12 | D | Plain case passes; see D3 |
| 1.13 | P | Reader and writer are refused; the master cannot be locked out |
| 1.14 | P | All 22 `execute` sites quote; hostile column names end as quoted identifiers. Two names equal in 63 bytes, or a column named `object_id`, fail cleanly but as a 500 (should be 422) |
| 1.15 | F | The access lists stay consistent across moves. See F2, F13, D4 |
| 1.16 | P | Probe 6 empty |
| 1.17 | F | Probe 9 is `f, f, f`. See F6 |

### 2. Login and sessions

| # | | Evidence |
|---|---|---|
| 2.1 | P | A planted cookie is not adopted |
| 2.2 | P | `session` holds `sha256(token)` only |
| 2.3 | P | `HttpOnly; SameSite=Lax; Path=/`; `Secure` with an https `PUBLIC_URL` on a local instance. Not observed on the deployed instance (no login was made there) |
| 2.4 | F | See F1. Logout, own password change, login as another user and deactivation close stream and socket within 0.06 s |
| 2.5 | P | 50 attempts each: 32.8 ms known, 32.7 ms unknown; identical bodies |
| 2.6 | F | See F14 |
| 2.7 | P | 20 parallel logins: other requests stay under 190 ms. See D5 |
| 2.8 | P | `set-password` enforces the length; no default, no reset route, no debug login. See D14 |
| 2.9 | P | An expired session is refused at once on every route. An already open stream lives up to 58 s longer (sweep every minute) |
| 2.10 | P | 117 routes, 475 requests without a valid session: all 401 or redirect to `/login`, except the four public routes |

### 3. Guards and headers

| # | | Evidence |
|---|---|---|
| 3.1 | P | 51 state-changing routes × 15 Origin/Referer variants: all 403, nothing changed |
| 3.2 | P | Ten foreign-origin variants refused on the socket upgrade |
| 3.3 | F | See F17. The other 65 GET routes change nothing |
| 3.4 | P | 253 HTML responses, none without the policy; no inline script. Also on the deployed login page |
| 3.5 | P | Markup seeded in 18 fields: escaped in 177 responses and in a browser on 20 pages. The two unescaped-output uses (`src/views/mod.rs`, `src/views/messages.rs`) have no comment at the use saying why they are safe. Pickers, board, calendar and chart (about 40 `innerHTML` in `web/`) were not exercised |
| 3.6 | P | A provoked 500 says only "Something went wrong". See D9 |
| 3.7 | F | See F16 |
| 3.8 | P | 13 admin routes as ordinary users: 404, nothing changed |
| 3.9 | F | JSON, forms, uploads and scopes are bounded. See F10 |
| 3.10 | F | See F12 |

### 4. Rich text, messages, files

| # | | Evidence |
|---|---|---|
| 4.1 | P | Script, image, unknown nodes, marks and attributes: all 422 |
| 4.2 | P | 22 hostile link targets refused in messages; rendered as `href=""` in documents |
| 4.3 | F | See F7, D11 |
| 4.4 | F | See F5 |
| 4.5 | F | See F4. Read-only updates are dropped; direct withdrawal closes the socket |
| 4.6 | F | See F11 |
| 4.7 | F | See F3. The chips themselves say "No access" |
| 4.8 | P | Nine hostile names; the disk holds only hashes |
| 4.9 | P | HTML and SVG named `.png` are served as attachments |
| 4.10 | P | `nosniff`, sandbox policy, `private, no-cache`; a restricted file answers 404 |
| 4.11 | P | 413 after 28 MB of a chunked 1 GB stream. See D10 |
| 4.12 | P | No image or archive library; type detection is a 16-byte compare |

### 5. Request to SQL

| # | | Evidence |
|---|---|---|
| 5.1 | P | About 55,000 hostile requests in every position: no injection |
| 5.2 | P | All 23 sites of built SQL read |
| 5.3 | P | Foreign column ids refused in cell update, filter, sort, group-by and chart |
| 5.4 | F | See F9. Saved and ad-hoc views are limited |
| 5.5 | P | Same chart, different users, different numbers; the message render cache serves nothing across rights |
| 5.6 | P | The incomplete hint does not change with the filter |
| 5.7 | F | Restricted objects are never found. See F3 |
| 5.8 | P | Every pool use read; 1,800 concurrent requests of three users: no answer for the wrong principal |
| 5.9 | P | One `set_config`, transaction-local |
| 5.10 | F | Connections return clean after 440 failing requests. See F8 |

### 6. Live channels

| # | | Evidence |
|---|---|---|
| 6.1 | F | A restricted scope delivers nothing. See F15, D6 |
| 6.2 | P | Another user's principal as scope delivers nothing |
| 6.3 | P | Payloads are ids only. See D7 |
| 6.4 | P | 500 streams with one cookie: 3 stay open. See D8 |
| 6.5 | P | Logout closes the stream in 0.02 s |

### 7. Deployment (deployed instance, read-only)

| # | | Evidence |
|---|---|---|
| 7.1 | P | All connections of the service are `facets_app`; no role has superuser or bypass-RLS |
| 7.2 | D | See D12 |
| 7.3 | P | PostgreSQL listens on loopback only; password authentication for TCP. The machine is shared: other local services could connect with the password |
| 7.4 | P | The service runs as `facets`; its state directory is `0750`. The container's `USER facets` was read in `deploy/Dockerfile`, not run |
| 7.5 | P | `PUBLIC_URL` matches; http redirects to https. No `Strict-Transport-Security` header is sent |
| 7.6 | P | See D13 |
| 7.7 | P | One day of service and database logs: no password, cookie or token. The repository holds placeholders only. The image layers were not inspected |
| 7.8 | P | Last night's database archive was restored into a local database: same policies, functions and grants as a fresh install; the server started and a login worked. The files archive was nearly empty, so restoring files was not exercised |

## Not checked

- 1.1: shadowing through the temporary schema.
- 2.3 on the deployed instance; 2.6 behind Docker or Caddy; 3.2 from a real foreign page.
- 3.5 for client-side pickers and view renderers.
- 4.3: crash resistance of the collaboration server against deeply nested or malformed
  updates; a link whose `href` is not a string; rich-text columns of rows and tickets.
- 5.1: the property tests of part 3 were not rerun by the reviewer (they run in
  `scripts/verify.sh`).
- Collaboration sockets per session are not capped by the code; not probed.
- 7.4 and 7.7 for the container image.
- F10 and F11 were not rerun by the coordinator.

## Tests added

- `sql/99_smoke.sql`: catalog probes 1 to 6, 8 and 9, run after every migration. Probes 2,
  3, 5, 6 and 9 also count column-level grants.
- `tests/security.rs`: two passing tests (1.9, 1.12) and nine ignored ones for F1, F2
  (two), F3, F6, F9, F12, F13, F14.
- No test yet for F4, F5, F7, F8, F10, F11, F15 to F19: they need a raw collaboration
  client, a browser, or a memory measurement. Each should get its test with its fix.

## Reproduction scripts

The reviewers' scripts are not part of the repository. They were written into the session's
scratch directory (`sec-a/` to `sec-d/`) and will be lost when it is cleared; the names
above refer to them. If they should be kept, copy them before that.
