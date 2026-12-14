# Facets: security review checklist

A reading order and a list of things to verify, for a review done by you or by a reviewer
that did not write the code. It covers the schema (v2) and the application.

**How to use it**

1. **Read** the named code for each section before looking at the checks.
2. **Probe:** each check says how to verify it. Do the probe; do not accept "the code looks
   right".
3. **Automate:** every probe that found something, and every probe that is cheap to repeat,
   becomes a test.
4. **Record** per check: pass, fail, or accepted risk with a reason. An unchecked item is not
   a pass.

If an agent does the review, start it in a fresh session with this file and the repository,
and tell it that it did not write the code and is paid for findings.

The catalog questions of section 1 are answered mechanically by nine SQL probes, printed in
that section. Run them first, and again after every migration.

**What an attacker wants here**, in order of damage: act as another user or as the master;
read objects they have no right to; run script in another user's browser; take the service
down; learn that something exists.

**The one fact that shapes everything:** the application role is trusted to say who the user
is (`app.principal`). So a single SQL injection anywhere is not a data leak, it is total
compromise: the attacker sets the principal to the master. Section 5 is therefore as
important as section 1.

---

## 1. Database: policies, grants, functions

Read: `sql/01_core.sql` from "Session and rights helpers" to "Row level security and grants",
then every `security definer` function in both files.

| # | Check | How to verify |
|---|---|---|
| 1.1 | No `security definer` function lacks a pinned `search_path` | Probe 1 returns nothing |
| 1.2 | Tables readable without RLS are only the catalog, workflows, `core_ref`, `membership`, `session` | Probe 2. Decide for each whether every signed-in user may read all of it. **`membership` shows who is in which group to everyone: decide whether that is wanted** |
| 1.3 | Direct writes are limited to `space`, `document`, `channel`, `ticket`, the `row_<n>` tables, `read_marker`, `session` | Probe 3. Each has an update policy demanding write, except `session` |
| 1.4 | Every view runs with the caller's rights | Probe 4 returns nothing; includes every generated `v_row_<n>` |
| 1.5 | Partitions are not reachable directly | Probe 5 returns nothing. Repeat after `partitions_ensure` has created new ones |
| 1.6 | Every function the application role may call checks rights itself | Probe 7 lists them (66 on the v2 baseline). For each: find the line that calls `can`, `has_right`, `is_master` or compares with `app_principal()`. A function with none must be harmless by construction; write down why |
| 1.7 | The helpers without a rights check leak nothing useful | `object_within(a, b)` and `workflow_for(facet, container)` answer about objects the caller cannot read. Ids are random, so this is an existence oracle only. Either revoke them from the application role or accept and record it |
| 1.8 | Internal functions are not callable | Probe 8 lists them; the smoke test tries three of them. Try the rest as the application role |
| 1.9 | No principal means no access | As the application role with `app.principal` unset and set to `''`: every table returns nothing and every function refuses. Also try a well-formed uuid that is no principal |
| 1.10 | The update policies cannot be used to move a row | `update document set object_id = <other id>` is refused (trigger); `update` cannot change `object.acl_id` because the role has no write on `object` |
| 1.11 | Rights are evaluated at statement time | Withdraw a right in one session; the other session's next statement fails. No rights are cached in the database |
| 1.12 | The owner rule cannot be used to keep access | A creator who loses write loses admin: verify `can(obj, 8)` turns false |
| 1.13 | `acl_set_inherits(false)` and `acl_grant(..., 0)` cannot lock out the master, and cannot be used by a non-admin | Try as writer, as owner, as admin |
| 1.14 | Dynamic SQL inside functions quotes everything | Read every `execute format(...)`. Identifiers must use `%I`, values `%L` or `using`. Column **display names** reach `%I` in `facet_view_refresh`: try names with quotes, semicolons, 200 characters, and two names equal in their first 63 bytes |
| 1.15 | Moving, deleting and restoring respect rights on both ends and cannot detach a subtree from its permissions | Move an object out of a restricted space as someone with write in both; check the effective acl afterwards |
| 1.16 | Every table with row level security has a read policy, so none is silently empty or silently open | Probe 6 returns nothing |
| 1.17 | The application role cannot create objects in the schema, and cannot read credentials or ACL entries | Probe 9 returns three times false |

### Probes

Run these as the schema owner, with `search_path` set to the application schema, for example
in `psql -U facets_owner facets`. Run them again after every migration and after
`partitions_ensure` has created new partitions.

**Probe 1: Privileged functions without a pinned search path**

Expect: no rows.

```sql
select p.proname
from pg_proc p
where p.pronamespace = current_schema()::regnamespace and p.prosecdef
  and not exists (select 1 from unnest(coalesce(p.proconfig, '{}')) c where c like 'search_path=%')
order by 1;
```

**Probe 2: Tables the application role can read that have no row level security**

Expect: only the catalog tables, the workflow tables, `core_ref`, `membership` and `session`.

```sql
select c.relname
from pg_class c
where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p')
  and not c.relispartition
  and has_table_privilege('app_user', c.oid, 'select') and not c.relrowsecurity
order by 1;
```

**Probe 3: Tables the application role can write directly**

Expect: a short, deliberate list: `space`, `document`, `channel`, `ticket`, every `row_<n>`, `read_marker`, `session`.

```sql
select c.relname,
       concat_ws(',', case when has_table_privilege('app_user', c.oid, 'insert') then 'insert' end,
                      case when has_table_privilege('app_user', c.oid, 'update') then 'update' end,
                      case when has_table_privilege('app_user', c.oid, 'delete') then 'delete' end) as may,
       c.relrowsecurity as rls
from pg_class c
where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
  and (has_table_privilege('app_user', c.oid, 'insert') or has_table_privilege('app_user', c.oid, 'update')
       or has_table_privilege('app_user', c.oid, 'delete'))
order by 1;
```

**Probe 4: Views that do not run with the caller's rights**

Expect: no rows.

```sql
select c.relname
from pg_class c
where c.relnamespace = current_schema()::regnamespace and c.relkind = 'v'
  and not coalesce('security_invoker=true' = any (c.reloptions), false)
order by 1;
```

**Probe 5: Partitions the application role can reach directly**

Expect: no rows.

```sql
select c.relname
from pg_class c
where c.relnamespace = current_schema()::regnamespace and c.relispartition
  and has_table_privilege('app_user', c.oid, 'select')
order by 1;
```

**Probe 6: Tables with row level security but no read policy**

Expect: no rows.

```sql
select c.relname
from pg_class c
where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p') and c.relrowsecurity
  and has_table_privilege('app_user', c.oid, 'select')
  and not exists (select 1 from pg_policy p where p.polrelid = c.oid and p.polcmd in ('r', '*'))
order by 1;
```

**Probe 7: Privileged functions the application role may execute**

Expect: a list of names (66 on the v2 baseline). The query proves nothing by itself; it is the worklist for check 1.6.

```sql
select count(*) as functions,
       string_agg(p.proname, ', ' order by p.proname) as names
from pg_proc p
where p.pronamespace = current_schema()::regnamespace and p.prosecdef
  and has_function_privilege('app_user', p.oid, 'execute');
```

**Probe 8: Privileged functions the application role may not execute**

Expect: the internal helpers. On the v2 baseline: `acl_recompute`, `acl_rematerialize`, `facet_secure`, `facet_view_refresh`, `mention_people`, `notification_add`, `object_create`, `object_guard_structural`, `principal_has_right`, `refs_replace`.

```sql
select string_agg(p.proname, ', ' order by p.proname) as names
from pg_proc p
where p.pronamespace = current_schema()::regnamespace and p.prosecdef
  and not has_function_privilege('app_user', p.oid, 'execute');
```

**Probe 9: Schema changes, credentials and ACL entries**

Expect: `f`, `f`, `f`.

```sql
select has_schema_privilege('app_user', current_schema(), 'create') as may_create,
       has_table_privilege('app_user', 'credential', 'select') as reads_credentials,
       has_table_privilege('app_user', 'acl_entry', 'select') as reads_acl_entries;
```

### Decisions the schema already made

Confirm you still agree, then mark each as accepted:

- A reader of an object sees the ids of everything it links to in `edge`, including targets
  they cannot read. They learn that something exists, not what it is.
- The log (`op`) is readable by whoever can read the object **now**. Someone granted access
  today can read old values, including values of columns dropped since.
- The master reads everything, including direct messages.
- Nothing is ever physically deleted. Erasing one person's data means dropping the database.

---

## 2. Login and sessions

Read: the auth module, the session extractor, the rate limiter, `auth_lookup`,
`auth_set_password`.

| # | Check | How to verify |
|---|---|---|
| 2.1 | A new token is issued at login; a token set before login is never adopted | Set a cookie value by hand, log in, compare |
| 2.2 | The table holds only the hash of the token | Read `session` after login |
| 2.3 | Cookie flags: `HttpOnly`, `SameSite=Lax`, `Secure` on https, path `/` | Response headers on the deployed instance |
| 2.4 | Logout, password change, deactivation and a login as another user end the affected sessions, including their open streams and sockets | Keep an event stream and an editor open in a second tab, then do each of the four |
| 2.5 | Unknown user and wrong password are indistinguishable in text and in time | Time 50 attempts of each |
| 2.6 | The rate limit cannot be reset by the client | Send a forged `X-Forwarded-For`. The limiter must use the peer address unless a trusted proxy is configured |
| 2.7 | Hashing runs off the async threads and its cost is bounded | 20 parallel logins must not stall other requests |
| 2.8 | The master password has no weaker path | `set-password` enforces the length rule; there is no default password, no reset route, no debug login |
| 2.9 | Expired sessions stop working at once | Set `expires_at` to the past and request a page |
| 2.10 | Session lookup happens before any other work, on every route including static-looking ones and both stream types | List the routes; for each, request without a cookie |

---

## 3. Request guards and headers

| # | Check | How to verify |
|---|---|---|
| 3.1 | Every state-changing route checks Origin | Replay each POST, PATCH and DELETE with a foreign Origin and with none |
| 3.2 | The WebSocket upgrade checks Origin | Connect from a page on another origin |
| 3.3 | No GET changes state | Read the route table |
| 3.4 | The Content-Security-Policy is present on every HTML response and forbids inline script and eval | Check a page, a fragment, the login page, an error page |
| 3.5 | No user content is rendered unescaped | Search the templates for the unescaped-output construct; each use must have a comment saying why it is safe |
| 3.6 | Errors do not leak internals | Provoke a 500: the body carries a request id, not a SQL message or a path |
| 3.7 | A foreign object answers 404, never 403 | For each route with an id: use the id of something restricted |
| 3.8 | Admin routes are closed | As an ordinary user: every `/admin` route and every admin fragment, GET and POST |
| 3.9 | Request sizes are bounded | Oversized JSON body, oversized form, 10,000 scopes on the event stream |
| 3.10 | The app role has a statement timeout | `show statement_timeout` as the application role. If it is 0, set one (10 s is a sane start): a slow view query must not hold a connection forever |

---

## 4. Rich text, messages, files

Read: the message validator and renderer, the collaboration server, the file routes.

| # | Check | How to verify |
|---|---|---|
| 4.1 | Messages: only the closed set of nodes and marks is accepted | Post JSON with a script node, an image, an unknown attribute, an event-handler attribute |
| 4.2 | Link targets are `http`, `https`, `mailto` or internal | `javascript:`, `data:`, mixed case, leading spaces and control characters, in a message and in a document |
| 4.3 | **Documents are not validated by the server.** The editor's schema is the only filter between a collaborator and the others' browsers | Write a script that connects to a document's WebSocket as a user with write and sends a Yjs update containing a script element, an element with `onerror`, a link with `javascript:`, an image with an external `src`. Open the document as another user. Nothing may execute or load |
| 4.4 | Caret labels cannot impersonate | Send awareness state with another user's name. The server must overwrite name and colour from the session |
| 4.5 | The collaboration server drops updates from read-only connections and after rights are withdrawn | Covered by part 3; repeat with a raw client |
| 4.6 | Document size is bounded | Send updates until the document reaches 50 MB; the server must refuse long before |
| 4.7 | Mention and embed chips show names only to those who may read the target | Mention a restricted page; view as someone without access |
| 4.8 | Files are stored under their hash only | Upload with the name `../../etc/passwd` and with a 300-character name |
| 4.9 | Only PNG, JPEG, GIF and WebP are ever served inline, by detected type | Upload HTML and SVG renamed to `.png` with type `image/png`; open the URL directly |
| 4.10 | File responses carry `nosniff`, the sandbox policy, and `Cache-Control: private` | Headers of a download; a restricted file must not be cacheable by a proxy |
| 4.11 | The upload limit holds during the stream | Send 1 GB with a small declared length |
| 4.12 | No server-side parsing of uploaded content | Search for image decoding or thumbnail generation. If present, it is attack surface: note the library and its limits |

---

## 5. From request to SQL

Read: the row query builder, the view specification compiler, search, and every place the
string "format!" or string concatenation is near a query.

| # | Check | How to verify |
|---|---|---|
| 5.1 | No request value becomes part of SQL text | The property tests of part 3. Then grep for query construction and read each site |
| 5.2 | Identifiers come from the catalog only and are validated and quoted | The same sites |
| 5.3 | Column ids in a request are checked against the table in the URL | Use a column id of another table in a cell update, a filter, a sort, a chart |
| 5.4 | View specifications have limits | 500 filters, deep nesting, a huge `in` list |
| 5.5 | Aggregates run as the caller and are not cached across users | Two users, different rights, same chart; read the caching code if any exists |
| 5.6 | The incomplete hint cannot be used as an oracle | Its value must not change with the filter |
| 5.7 | Search runs under the caller's rights and excerpts come only from readable rows | Search for a word that occurs only in a restricted document |
| 5.8 | Every query runs inside the request's transaction with the principal set | Find every pool use. A query on a bare pool connection sees nothing at best and the previous request's principal at worst |
| 5.9 | The principal is transaction-local | `set_config(..., true)`. Search for `false` in that call and for `SET` without `LOCAL` |
| 5.10 | A connection returned to the pool carries no state | After an error path, the next request on that connection must not be inside the old transaction |

---

## 6. Live channels

| # | Check | How to verify |
|---|---|---|
| 6.1 | Event scopes are checked at subscribe time and unreadable ones dropped | Subscribe to a restricted id; change it as the owner |
| 6.2 | Another user's principal id is refused as a scope | Subscribe to it; trigger a notification for them |
| 6.3 | Events carry ids only | Read the payload |
| 6.4 | Streams are bounded per session | Open 500 streams with one cookie |
| 6.5 | A stream ends when its session ends | See 2.4 |

---

## 7. Deployment

| # | Check | How to verify |
|---|---|---|
| 7.1 | The running application uses the application role, never the owner | Its connection string; `select current_user` in a debug log line at start |
| 7.2 | The owner connection string is absent in production, or the migration step is separate | The environment of the running container |
| 7.3 | The database accepts connections only from the application | `pg_hba.conf`, published ports of the Compose file |
| 7.4 | The container runs as a non-root user and the files directory is not world-readable | `id` inside the container; directory modes |
| 7.5 | `PUBLIC_URL` matches the real origin | Otherwise the Origin check and the Secure flag are wrong |
| 7.6 | Dependencies have no known advisories | `cargo audit`, `npm audit`; add both to `scripts/verify.sh` |
| 7.7 | Secrets are not in the image, the repository or the logs | Search the image layers and one day of logs for the passwords and a session token |
| 7.8 | A backup can be restored | Restore database and files onto a fresh machine and log in |

---

## 8. Export (to check once it exists)

| # | Check | How to verify |
|---|---|---|
| 8.1 | The export contains only what the caller can read | Export a space as a user for whom one row and one page are restricted |
| 8.2 | File names inside the archive are sanitised | Titles with `../`, with a leading `/`, with a NUL, 300 characters long, and two equal titles |
| 8.3 | CSV cells cannot run as formulas | Export a row whose cells start with `=`, `+`, `-` and `@`; each must arrive prefixed with a single quote |
| 8.4 | Size and time are bounded and the job is tied to the session | Export the largest space; cancel halfway |
| 8.5 | The archive is not kept, or is kept privately and deleted | Where the bytes are while downloading and afterwards |

---

## 9. Result sheet

Copy this table into your notes and fill it. A review is finished when no row is empty.

| Section | Pass | Fail | Accepted risk | Notes |
|---|---|---|---|---|
| 1 Database | | | | |
| 2 Login and sessions | | | | |
| 3 Guards and headers | | | | |
| 4 Rich text, messages, files | | | | |
| 5 Request to SQL | | | | |
| 6 Live channels | | | | |
| 7 Deployment | | | | |
| 8 Export | | | | |

Where I would expect findings, from what I know of the code: 4.3, 4.4, 2.6, 3.10 and 1.7.
