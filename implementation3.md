# Facets: implementation specification, part 3 (fixes and unit tests)

Parts 1 and 2 produced a working product. A two-user review of the deployed instance
confirmed the core behaviour: live updates in both directions, merged collaborative editing,
row-level restriction with recomputed aggregates and the "May be incomplete" hint,
comment-only access, mentions, assignment and notifications. No stall occurred.

This part adds **no features**. It does two things:

- **Part A** fixes the defects the review found and closes the checks it could not make.
- **Part B** gives the code a proper base of unit tests, which it does not have yet in the
  sense meant here: fast tests of pure logic, without database, network or browser.

`implementation.md` and `implementation2.md` stay in force. Where this file disagrees with
them, this file wins. Where any of them disagrees with the SQL in `sql/`, the SQL wins.

---

## 0. Before anything else

1. Run `scripts/verify.sh` and record the result. Fix whatever fails first.
2. In `CLAUDE.md`, change the sentence naming the specifications so that it lists
   `implementation.md`, `implementation2.md` and `implementation3.md`, and point the "Done"
   paragraph at `implementation3.md` section 9. Change nothing else in that file.
3. Existing migrations stay untouched. Database changes, if any are needed, go into new
   numbered files with smoke checks.

**Rule for part A:** every fix comes with a test that fails on the code as it is now and
passes afterwards. Write the test first, watch it fail, then fix. Name that test in the final
report next to the defect.

---

# Part A: fixes

## 1. Confirmed defects

### 1.1 "New ticket" creates an untitled ticket and leaves it closed

Observed: on a space's ticket board, "New ticket" added a card "Untitled" in the first column.
Nothing opened, focus stayed on the button, and the title typed next went nowhere.

Required:

- "New ticket", from the board, the grid, the create bar and the sidebar "+" menu, creates the
  ticket and opens it in the side panel with the title field focused and its text selected.
- Typing replaces "Untitled"; Enter or leaving the field saves; the card on the board
  updates at once. Escape closes the panel and keeps the ticket.
- General rule, to be checked for every creatable kind (document, table, channel, space,
  ticket, view, table row): after creating, the user can type the name immediately without
  another click.

### 1.2 A tab keeps showing the previous user after the session changed

Observed: with two tabs in one browser, signing in as another user in the second tab changed
the session of the first. The first tab went on displaying the old user and its controls,
while its requests already ran as the new user.

Required:

- Every full page states the principal it was rendered for (for example in a `<meta>`
  element). Every fragment and JSON response carries that principal in a response header.
  The shell compares the two on each response; on a mismatch it stops and reloads the page.
- A response with status 401 to a fragment, API or event-stream request sends the browser to
  `/login` instead of failing silently.
- Signing in while the request carries a valid session cookie of a different principal
  deletes that old session.
- Long-lived connections belong to their session: when a session is deleted (logout,
  replaced on login, password change, deactivation, expiry), the server closes that session's
  event streams and WebSockets. Keep a registry from session to connections for this.

### 1.3 Hidden system spaces appear in pickers

Observed: the "Embed a view" picker listed "Direct messages" and "Directory" as spaces.

Required:

- One function defines the spaces a user may navigate to: readable, not deleted, and not the
  `directory` or `direct` entries of `core_ref`, for the master as well.
- Every place that lists spaces or their contents for choosing uses it: sidebar tree, embed
  picker, move dialog, "make an X from this" dialog, search and palette results of kind
  space, workflow override menus, and any other picker found by searching the code.

### 1.4 The text bubble menu appears on a selected embedded view

Observed: right after inserting an embedded view, the block was selected and the text
formatting menu appeared, covering the line above.

Required:

- The bubble menu shows only for a non-empty text selection. It never shows for a selected
  block node (embedded view, image, horizontal rule), inside a code block, or in read-only
  mode.
- A selected embedded view or image shows a visible outline and its own small controls
  (open source, remove).

### 1.5 Empty pickers use table wording

Observed: the assignee picker said "No rows to link to" when no user existed.

Required: the empty and no-match texts depend on what is being picked.

| Picker | Nothing exists | Nothing matches |
|---|---|---|
| People (assignee, share, mention) | "No users yet" | "No matching people" |
| Relation to a table | "No rows in *table* yet" | "No matching rows" |
| File | "No files yet" | "No matching files" |

## 2. Behaviour the review could not confirm

For each item: write the test first. If it passes, keep the test and move on. If it fails,
fix the code.

| # | Behaviour | Test level |
|---|---|---|
| 1 | **Rights withdrawn while a page is open.** A user is editing a document; the owner lowers them to "Can comment". Within 5 seconds, without reload: the editor and title become read-only, the comment box stays usable. From the moment of the change the server applies no further updates from that connection, and nothing typed after it is stored. Raising the level again restores editing without reload | integration and end-to-end |
| 2 | **The incomplete hint on embedded views.** A chart or grid embedded in a document shows the "May be incomplete" chip under the same condition as on the table page | end-to-end |
| 3 | **Refused board drag.** Dragging a card to a state the workflow does not allow snaps it back and shows a toast with the reason; while dragging, columns that are not allowed from the card's state are dimmed | end-to-end |
| 4 | **Hover toolbars without a mouse.** Every message toolbar action (reply in thread, edit, make a ticket, make a document, copy link, delete) can be reached with Tab and triggered with Enter, and the toolbar shows while focus is inside the message | end-to-end |
| 5 | **Inbox on the recipient's side.** A mention and an assignment each produce one entry for the recipient, the badge rises without reload, opening the entry marks it read | end-to-end |
| 6 | **File upload** end to end: attach to a document, image inline in rich text, file column in a table, download rights for a third user | end-to-end |
| 7 | **Direct messages** between two users; a third user sees nothing | end-to-end |
| 8 | **Board and calendar views on a table** (not only on tickets), including drag | end-to-end |
| 9 | **Restore from trash** for each kind, with a channel bringing its messages back | integration |

For item 1 the server must not rely on the rights it read when the connection opened. Re-read
the caller's rights for a collaboration connection when a permission change is logged for
the object or any of its containers, and at least every 5 seconds while updates arrive.

## 3. Links in rich text and messages

Not observed as a defect, but not verified either, and it is a security boundary: a link's
target must be an `http`, `https` or `mailto` address, or a path inside the application.
Reject or strip anything else (`javascript:`, `data:`, `vbscript:`, unknown schemes,
whitespace or control characters before the scheme) in three places: the message validator,
the server-side renderer, and the editor's link input. Unit tests in section 5 cover it.

---

# Part B: unit tests

## 4. What counts as a unit test here

- It runs without PostgreSQL, without a network socket and without a browser.
- It tests one function or one small module through its public interface.
- It is deterministic: time, randomness and ids are passed in or faked.
- The whole unit suite finishes in under 30 seconds.

Integration tests (HTTP against a real database) and end-to-end tests stay as they are and
remain mandatory. They are not replaced by unit tests; they sit above them.

### Make the logic testable first

Much of the logic listed below probably lives inside request handlers today. Move it out:

- A handler parses the request, calls a pure function, runs the query, renders. The decisions
  (validate, compile, decide, format) are in the pure function.
- A pure function takes plain values and returns plain values or a typed error. It does not
  take a connection, a request, or the clock.
- Time comes from a clock parameter; random bytes from a generator parameter.
- Do this refactoring without changing behaviour: the integration suite must stay green
  after each module is extracted.

### Tools

- Rust: the built-in test harness, unit tests next to the code in `#[cfg(test)]` modules.
  `proptest` is allowed as a development dependency for the property tests named below.
- TypeScript: Vitest, with jsdom only where a test needs the DOM.
- Coverage: `cargo llvm-cov` for Rust and Vitest's coverage for TypeScript. Read each tool's
  documentation for the current flags.

## 5. Required unit tests, Rust

Each bullet is a set of cases to cover, not a single test. Table-driven tests are preferred.

### View specification compiler (highest priority)

- Every filter operator against every column kind it is allowed for, checking the generated
  SQL fragment and the bound values.
- Every operator against every kind it is **not** allowed for is rejected.
- Unknown column id, a column id of another table, a dropped column: rejected.
- Pseudo-columns `state`, `created_at`, `created_by` in filter, sort and group-by.
- Sort with several keys; group-by on state, text, boolean and relation columns.
- Each aggregate (count, sum, average, minimum, maximum), and sum or average on a
  non-numeric column rejected.
- Chart with and without a series column; the single-number tile.
- Empty specification, oversized specification, deeply nested or malformed JSON.
- **Property:** for arbitrary strings as filter values, the SQL text contains none of the
  value's characters; values appear only in the bind list.
- **Property:** every identifier in the SQL text comes from the catalog passed in and
  matches the identifier pattern.

### Row query builder for tables

- Paging, sorting and the global text search across kinds.
- Column list built from the catalog only; dropped columns absent.
- Value conversion per kind for writes: valid and invalid input for integer, numeric,
  boolean, date, timestamp, relation; empty string to null.

### Message content: validation, projection, rendering

- Each allowed node and mark is accepted; each disallowed one is rejected (table, image,
  heading, unknown node, unknown mark, unknown attribute).
- Limits: text length, nesting depth, number of nodes.
- Projection to plain text: paragraphs, lists, code block, hard break, mention.
- Mention extraction: ids, duplicates, malformed ids.
- Link targets (section 3): allowed and rejected schemes, mixed case, leading whitespace and
  control characters, relative paths.
- **Property:** for arbitrary text content, the rendered HTML, parsed again, contains no
  element or attribute outside the renderer's own fixed set, and the text round-trips.

### Rich-text projection from the collaborative document

- Blocks to lines; nested lists; task items; code block; embedded view and image
  placeholders.
- Mention and embed extraction from a document.
- Initial content built from plain text: one paragraph per line, empty lines preserved, and
  the projection of the built document equals the input.

### Collaboration protocol

- Decoding and encoding of each sync and awareness message type; a truncated or malformed
  frame is an error, not a panic.
- A read-only connection: updates are dropped, sync requests are still answered.
- The rights re-check decision (section 2, item 1) as a pure function of last check time,
  current time and pending permission events.

### Files

- Media type detection from content for PNG, JPEG, GIF, WebP, PDF, HTML, SVG, plain text,
  empty input, and a file whose claimed type contradicts its content.
- The inline-or-attachment decision as a table over detected types.
- `Content-Disposition` for plain, non-ASCII, very long and hostile file names (quotes,
  newlines, path separators).
- Storage path from a hash; rejection of anything that is not a hash.
- The size limit against a fake reader that yields more than the limit, exactly the limit,
  and fails midway.

### Sessions, login, request guards

- Token length and encoding; the stored hash; equality of hash for the same token.
- Cookie attributes for http and https `PUBLIC_URL`.
- Sliding expiry: when to refresh, when a session counts as expired, with an injected clock.
- Rate limiter: under the limit, at the limit, window roll-over, separate keys, injected
  clock.
- Origin check: matching and mismatching scheme, host and port; missing Origin with and
  without Referer; malformed values.
- The principal-mismatch rule of section 1.2 as a pure comparison.

### Rights, sharing, workflows, notifications

- Share level to bits and back; which controls a bitmask enables (edit, comment, schema,
  share), as one table.
- The navigable-spaces filter of section 1.3 over a small in-memory tree.
- Workflow definition validation: exactly one initial state, unique names, transitions
  between existing states, removal of a state that is in use refused, state order.
- Allowed target states for a given state, used by the board and the state menu.
- Notification recipients as a pure function: mention, reply, assignment and state change;
  never the actor; group mention expanded; people without read access removed.

### Event hub

- Delivery by scope: object match, container match, no match.
- A principal id as scope is accepted only for the subscriber's own id.
- A subscriber whose queue is full is dropped and the sender does not block.
- Closing all connections of one session (section 1.2).

### Infrastructure

- SQLSTATE to HTTP status mapping, including the lock-timeout code.
- Identifier validation.
- Configuration parsing: defaults, invalid values, missing required values.
- Migration ordering and the skip logic for applied files.
- Text helpers: singular and plural, relative time ("just now", "5 minutes ago"), ticket
  number formatting, initials and colour derived from an id (stable for the same id).

## 6. Required unit tests, TypeScript

- Cell formatting and parsing per column kind, including locale-formatted numbers and dates.
- Date picker: typed entry in ISO form, invalid dates, leap years, month navigation across
  years, clearing.
- Optimistic cell update: apply, confirm, revert on failure, a second edit while the first is
  pending.
- View settings: building the specification from the controls, and the "changed since
  saved" comparison that shows the Save button.
- Filter builder: each operator per kind to its JSON form.
- Slash menu and mention menu: filtering, ordering, keyboard movement with wrap-around.
- Quick-open palette: result grouping and keyboard movement.
- Event-stream client: reconnect with back-off as a state machine with a fake timer; scope
  list capped; redirect on 401.
- Session mismatch detector (section 1.2).
- Unread counters: applying events, marking read, never counting the user's own messages.
- Message list grouping by day and by author with the five-minute rule.
- Bubble menu visibility rule (section 1.4) as a pure function of the selection.
- Picker empty-state text (section 1.5).

## 7. Coverage

- Print a coverage summary for both suites in `scripts/verify.sh`.
- Required minimum: 85 % of lines in the Rust modules that hold the logic of section 5, and
  85 % in the TypeScript modules of section 6. Handlers, templates and start-up code are not
  counted. `verify.sh` fails below the minimum.
- Coverage is a floor, not the goal. A listed case that is missing is a gap even at 100 %.

---

## 8. Order of work

1. Baseline and `CLAUDE.md` (section 0).
2. Unit-test tooling: Vitest, coverage for both languages, two new stages at the front of
   `scripts/verify.sh` (`unit-rust`, `unit-web`) that run before anything needing a database.
3. Extract and test, one module at a time, in the order of section 5: write the tests,
   extract the pure function, keep the integration suite green. Then section 6.
4. Link target rule (section 3), driven by its unit tests.
5. The five defects of section 1, each test first.
6. The nine checks of section 2, each test first.
7. Coverage thresholds on; full `scripts/verify.sh`; visual review of the changed screens
   (ticket panel on create, embedded view selected, the three picker empty states), appended
   to `e2e/screenshots/REVIEW.md`.

Commit after each module in step 3 and after each defect in step 5.

## 9. Definition of done

1. Each defect in section 1 is fixed and has a named test that failed before the fix.
2. Each row of the table in section 2 has a passing test at the stated level.
3. The link target rule holds in the validator, the renderer and the editor.
4. Every bullet of sections 5 and 6 is covered by unit tests; the final report maps each
   bullet to its test module.
5. The unit suites run without database, network and browser, and finish in under
   30 seconds; the report states the measured times and the number of tests per suite.
6. Coverage meets section 7, and the summary is shown.
7. The integration and end-to-end suites of parts 1 and 2 still pass.
8. `scripts/verify.sh` was run on the final tree and its complete output, ending in
   `VERIFY OK`, is shown in the conversation.
9. No feature was added, and no existing migration was edited.
10. A final report lists, per defect, the cause and the test; per section-2 item, whether the
    code already behaved correctly or had to be fixed; and every deviation or skipped item.

Suggested goal condition:

> Read CLAUDE.md, implementation.md, implementation2.md and implementation3.md. Implement
> implementation3.md completely, in the order of its section 8, and add no features. Done
> when every item of its section 9 holds, `scripts/verify.sh` has been run on the final tree
> and its full output ending in `VERIFY OK`, including the unit-test counts, timings and
> coverage summaries, is shown here, and a final report maps every bullet of sections 5 and 6
> to a test module and lists per defect its cause and its test, plus any deviation or
> skipped item.
