-- 99_smoke.sql
-- Checks the core invariants against the seeded data. Rolls everything back.
-- Run with psql as the schema owner after every migration (sql/0*.sql).
-- The owner must be a member of app_user (grant app_user to <owner>), because the script switches role.
-- Any failure aborts the script.

\set ON_ERROR_STOP on
begin;

-- Alice administers Home. Created by the master, like every user.
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  alice uuid := principal_create('user', 'alice');
begin
  perform acl_grant((select object_id from core_ref where name = 'home'), alice, 15);
end $$;

create temp table ctx as
select (select object_id from principal where name = 'alice')  as admin,
       (select object_id from core_ref  where name = 'home')   as home,
       (select object_id from document  where title = 'Welcome') as doc,
       (select object_id from datatable where name = 'Contacts') as contacts,
       (select object_id from datatable where name = 'Companies') as companies;
grant select on ctx to app_user;

-- A second user and a private space under Home that only the system principal can read.
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  priv uuid;
  bob  uuid;
  outer_space uuid;
begin
  bob  := principal_create('user', 'bob');
  -- Not inside Home: whoever administers a space keeps that right on everything in it
  -- (07_security.sql), and alice administers Home.
  outer_space := space_create('Outer');
  perform acl_grant(outer_space, everyone_principal(), 1);
  priv := space_create('Private', outer_space);
  perform acl_override(priv);
  perform acl_set_inherits(priv, false);   -- keeps the caller (system) as admin
  perform document_create(priv, 'Secret plan', 'Not for everyone.');
  create temp table ctx2 as select priv, bob, outer_space;
  grant select on ctx2 to app_user;
end $$;

set local role app_user;

-- 1. No principal set: nothing is visible.
select set_config('app.principal', '', true);
do $$ begin
  assert (select count(*) from object) = 0, 'objects visible without a principal';
  assert (select count(*) from document) = 0, 'documents visible without a principal';
end $$;

-- 2. As admin: Home content is visible, the private space is not.
select set_config('app.principal', (select admin::text from ctx), true);
do $$
declare
  v_contacts text := (select 'v_' || f.pg_table from datatable d join facet_def f on f.id = d.row_facet
                      where d.name = 'Contacts');
  n int;
begin
  assert (select count(*) from document) = 1, 'admin must see exactly the Welcome document';
  assert not exists (select 1 from space where name = 'Private'), 'private space leaked';
  execute format('select count(*) from %I', v_contacts) into n;
  assert n = 2, 'admin must see both contacts';

  -- 3. The invisible-rows marker is on for Home and off for a table without hidden parts.
  assert scope_incomplete((select outer_space from ctx2)), 'marker must be on for the space around Private';
  assert not scope_incomplete((select home from ctx)), 'marker must be off for Home';
  assert not scope_incomplete((select contacts from ctx)), 'marker must be off for Contacts';

  -- 4. Relation columns produce edges; backlinks are a lookup on dst.
  assert (select count(*) from edge where kind = 'relation') = 2, 'expected two relation edges';

  -- 5. Workflow: draft -> approved is illegal, draft -> review -> approved is legal.
  begin
    perform object_set_state((select doc from ctx), 'approved');
    assert false, 'illegal transition was accepted';
  exception when raise_exception then null;
  end;
  perform object_set_state((select doc from ctx), 'review');
  perform object_set_state((select doc from ctx), 'approved');
  assert (select s.name from object o join workflow_state s
            on s.workflow_id = o.workflow_id and s.id = o.state_id
          where o.id = (select doc from ctx)) = 'approved', 'state not updated';

  -- 6. Direct updates on facet rows are allowed with write rights and are logged.
  update document set title = 'Welcome!' where object_id = (select doc from ctx);
  assert exists (select 1 from op where object_id = (select doc from ctx) and kind = 'set'),
    'title change not logged';
  -- Rich text is the exception: it changes only through richtext_save (07_security.sql).
  begin
    update document set body = body || ' Edited.' where object_id = (select doc from ctx);
    assert false, 'a direct write of rich text was accepted';
  exception when raise_exception then null;
  end;
  perform richtext_save((select doc from ctx),
    (select c.id from column_def c where c.facet_id = facet('document') and c.pg_name = 'body'),
    '\x00'::bytea, 'Edited.');
  assert exists (select 1 from op where object_id = (select doc from ctx)
                 and kind = 'text_version' and new is null), 'rich text must log a version mark only';

  -- 7. The master table cannot be written directly.
  begin
    update object set deleted_at = now() where id = (select doc from ctx);
    assert false, 'direct write to object was accepted';
  exception when insufficient_privilege then null;
  end;

  -- 8. Writing into the private space is refused.
  begin
    perform document_create((select priv from ctx2), 'Intruder');
    assert false, 'write into private space was accepted';
  exception when insufficient_privilege then null;
  end;

  -- 9. Root objects cannot be moved.
  begin
    perform object_move((select home from ctx), (select contacts from ctx));
    assert false, 'root move was accepted';
  exception when raise_exception then null;
  end;
end $$;

-- 10. Move: a document moved into the private space takes that space's acl and disappears for admin.
reset role;
select set_config('app.principal', system_principal()::text, true);
select object_move((select doc from ctx), (select priv from ctx2));
do $$ begin
  assert (select acl_id from object where id = (select doc from ctx))
       = (select acl_id from object where id = (select priv from ctx2)), 'acl not rematerialized on move';
end $$;

-- 11. Cycle check on a real subtree.
do $$
declare
  a uuid := space_create('A', (select home from ctx));
  b uuid := space_create('B', a);
begin
  begin
    perform object_move(a, b);
    assert false, 'cycle was accepted';
  exception when raise_exception then null;
  end;

  -- 12. Override below an override: nested acl is re-parented, effective rights follow.
  perform acl_override(b);
  perform acl_override(a);
  assert (select parent_id from acl where owner_object = b) = (select id from acl where owner_object = a),
    'nested override not parented to the new acl';

  -- 13. Soft delete cascades with one timestamp.
  perform object_delete(a);
  assert (select count(distinct deleted_at) from object where id in (a, b)) = 1, 'delete did not cascade';
end $$;

set local role app_user;
select set_config('app.principal', (select admin::text from ctx), true);
do $$ begin
  assert (select count(*) from document) = 0, 'moved document still visible to admin';
end $$;

-- 14. Bob is in "everyone": he reads Home and may write there, but has no admin right.
select set_config('app.principal', (select bob::text from ctx2), true);
do $$ begin
  assert (select count(*) from datatable) = 2, 'bob must see both tables';
  begin
    perform datatable_add_column((select contacts from ctx), 'Phone', 'text');
    assert false, 'schema change without admin right was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 15. Login: the master sets passwords, users change only their own, lookup works without a principal.
reset role;
select set_config('app.principal', system_principal()::text, true);
select auth_set_password((select admin from ctx), '$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA');
do $$
declare
  ro uuid;
begin
  assert not exists (select 1 from principal where name = 'admin'), 'seeded admin must be gone';
  begin
    perform auth_set_password((select admin from ctx), 'plaintext');
    assert false, 'non-Argon2id hash was accepted';
  exception when raise_exception then null;
  end;
  -- a read-only space for check 17
  ro := space_create('ReadOnly', (select home from ctx));
  perform acl_override(ro);
  perform acl_set_inherits(ro, false);
  perform acl_grant(ro, everyone_principal(), 1);
  create temp table ctx3 as select document_create(ro, 'Policy', 'v1') as rodoc;
  grant select on ctx3 to app_user;
end $$;

set local role app_user;
select set_config('app.principal', '', true);
do $$ begin
  assert (select count(*) from auth_lookup('alice')) = 1, 'lookup must work before login';
  assert (select count(*) from auth_lookup('bob')) = 0, 'no password, no login';
  assert (select count(*) from auth_lookup('everyone')) = 0, 'groups cannot log in';
  begin
    perform 1 from credential;
    assert false, 'credential table is readable';
  exception when insufficient_privilege then null;
  end;
end $$;

select set_config('app.principal', (select bob::text from ctx2), true);
do $$ begin
  begin
    perform auth_set_password((select admin from ctx), '$argon2id$x');
    assert false, 'bob changed alice''s password';
  exception when insufficient_privilege then null;
  end;
  perform auth_set_password((select bob from ctx2), '$argon2id$own');
  assert (select count(*) from auth_lookup('bob')) = 1, 'bob could not set his own password';
end $$;

-- 16. Column rename and drop, as alice (admin on Home).
select set_config('app.principal', (select admin::text from ctx), true);
do $$
declare
  f int := (select row_facet from datatable where name = 'Contacts');
  v text := 'v_row_' || f;
  n int;
begin
  perform facet_rename_column((select id from column_def where facet_id = f and name = 'Email'), 'E-mail');
  execute format('select count("E-mail") from %I', v) into n;
  assert n = 2, 'renamed column missing in view';

  perform facet_drop_column((select id from column_def where facet_id = f and name = 'Company'));
  assert not exists (select 1 from information_schema.columns
                     where table_name = v and column_name = 'Company'), 'dropped column still in view';
  assert (select count(*) from edge where kind = 'relation') = 0, 'edges of dropped column remain';

  begin
    perform facet_drop_column((select id from column_def where facet_id = facet('document') and name = 'Body'));
    assert false, 'system column was dropped';
  exception when raise_exception then null;
  end;
end $$;

-- 17. Rich text: state and projection are written together and logged as a version mark.
do $$
declare
  f   int  := (select row_facet from datatable where name = 'Contacts');
  col int  := (select id from column_def where facet_id = f and name = 'Notes');
  pg  text := (select pg_name from column_def where id = col);
  r   uuid;
  txt text;
begin
  execute format('select object_id from %I limit 1', 'row_' || f) into r;
  perform richtext_save(r, col, '\x0102'::bytea, 'Projected text');
  execute format('select %I from %I where object_id = $1', pg, 'row_' || f) into txt using r;
  assert txt = 'Projected text', 'projection not written';
  assert (select state from richtext_state where object_id = r and column_id = col) = '\x0102'::bytea,
    'state not written';
  assert exists (select 1 from op where object_id = r and kind = 'text_version' and column_id = col),
    'no version mark';
  begin
    insert into richtext_state (object_id, column_id, state) values (r, col, ''::bytea);
    assert false, 'direct write to richtext_state was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- Bob reads the read-only document but cannot save into it.
select set_config('app.principal', (select bob::text from ctx2), true);
do $$ begin
  assert (select count(*) from document where object_id = (select rodoc from ctx3)) = 1, 'bob must read it';
  begin
    perform richtext_save((select rodoc from ctx3),
      (select id from column_def where facet_id = facet('document') and name = 'Body'), ''::bytea, 'x');
    assert false, 'save without write right was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 18. Navigation view, breadcrumb and rights helper, as bob.
do $$ begin
  assert exists (select 1 from node where facet = 'space' and title = 'Home'), 'Home missing in node';
  assert not exists (select 1 from node where title = 'Private'), 'private space leaked into node';
  assert (select string_agg(title, ' / ' order by depth desc) from node_path((select rodoc from ctx3)))
       = 'Home / ReadOnly / Policy', 'breadcrumb wrong';
  assert my_rights((select home from ctx)) = 7, 'bob must have read, comment, write on Home';
  assert my_rights((select rodoc from ctx3)) = 1, 'bob must be read-only on the policy';
  assert my_rights((select priv from ctx2)) = 0, 'bob must have nothing on Private';
  begin
    perform * from acl_list((select home from ctx));
    assert false, 'acl_list without admin right was accepted';
  exception when insufficient_privilege then null;
  end;
  assert (select is_override from acl_info((select home from ctx))), 'Home must be an override point';
  assert not (select is_override from acl_info((select contacts from ctx))), 'Contacts must inherit';
end $$;

-- 19. Sharing list as alice; sessions are usable by the application role.
select set_config('app.principal', (select admin::text from ctx), true);
do $$ begin
  assert (select count(*) from acl_list((select home from ctx)) where direct) = 3,
    'Home must list system, everyone and alice as direct entries';
  insert into session (token_hash, principal_id, expires_at)
    values ('\x00'::bytea, (select admin from ctx), now() + interval '1 day');
  assert (select count(*) from session) = 1, 'session not stored';
  begin
    perform group_set_member(everyone_principal(), (select admin from ctx), false);
    assert false, 'non-master changed group membership';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 20. Groups: a grant to a group reaches its members.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  g uuid := principal_create('group', 'editors');
begin
  perform group_set_member(g, (select bob from ctx2), true);
  perform acl_grant((select priv from ctx2), g, 5);
  begin
    perform group_set_member(g, everyone_principal(), true);
    assert false, 'nested group was accepted';
  exception when raise_exception then null;
  end;
end $$;

set local role app_user;
select set_config('app.principal', (select bob::text from ctx2), true);
do $$ begin
  assert my_rights((select priv from ctx2)) = 5, 'group grant did not reach bob';
  assert exists (select 1 from node where title = 'Private'), 'bob must now see Private';
  assert not scope_incomplete((select home from ctx)), 'marker must be off once everything is readable';
end $$;

-- 21. Restore: brings back exactly the deleted subtree; a deleted container must be restored first.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  a uuid := space_create('Trash test', (select home from ctx));
  d uuid := document_create(a, 'Inside');
begin
  perform object_delete(a);
  begin
    perform object_restore(d);
    assert false, 'restore below a deleted container was accepted';
  exception when raise_exception then null;
  end;
  perform object_restore(a);
  assert (select count(*) from object where id in (a, d) and deleted_at is null) = 2, 'restore incomplete';
  assert exists (select 1 from op where object_id = a and kind = 'restore'), 'restore not logged';
end $$;

-- 22. The full-text index expression is usable.
do $$ begin
  assert exists (select 1 from document
                 where to_tsvector('simple', title || ' ' || body)
                       @@ websearch_to_tsquery('simple', 'policy')), 'full-text search found nothing';
end $$;

-- 23. Owner rule: the creator of a table defines its columns; another writer does not.
reset role;
select set_config('app.principal', system_principal()::text, true);
create temp table ctx4 as select principal_create('user', 'carol') as carol;
grant select on ctx4 to app_user;

set local role app_user;
select set_config('app.principal', (select bob::text from ctx2), true);
create temp table ctx5 as select datatable_create((select home from ctx), 'Bobs table') as t;
grant select on ctx5 to app_user;
do $$ begin
  perform datatable_add_column((select t from ctx5), 'Title', 'text');
  assert my_rights((select t from ctx5)) = 15, 'creator must see the admin bit';
end $$;

select set_config('app.principal', (select carol::text from ctx4), true);
do $$ begin
  assert my_rights((select t from ctx5)) = 7, 'carol is a writer, not an owner';
  perform row_create((select t from ctx5), '{"Title": "by carol"}');
  begin
    perform datatable_add_column((select t from ctx5), 'Nope', 'text');
    assert false, 'non-owner writer changed the schema';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 24. The master keeps access when a user restricts their own page to themselves.
select set_config('app.principal', (select bob::text from ctx2), true);
create temp table ctx6 as select document_create((select home from ctx), 'Bob only') as d;
grant select on ctx6 to app_user;
do $$ begin
  perform acl_override((select d from ctx6));
  perform acl_set_inherits((select d from ctx6), false);
end $$;
select set_config('app.principal', (select carol::text from ctx4), true);
do $$ begin
  assert my_rights((select d from ctx6)) = 0, 'carol must not see bob''s restricted page';
end $$;
select set_config('app.principal', system_principal()::text, true);
do $$ begin
  assert my_rights((select d from ctx6)) = 15, 'master lost access';
  assert exists (select 1 from node where id = (select d from ctx6)), 'master cannot see the page';
  assert not scope_incomplete((select home from ctx)), 'nothing is invisible to the master';
end $$;


-- ===========================================================================
-- Part 2 (05_part2_model.sql, 06_part2_functions.sql)
-- ===========================================================================

reset role;
select set_config('app.principal', system_principal()::text, true);
create temp table p2 (k text primary key, id uuid);
grant all on p2 to app_user;
create function pg_temp.g(p_k text) returns uuid language sql as
  'select id from p2 where k = p_k';
create function pg_temp.priority(p_label text) returns int language sql as
  $f$ select ch.id from column_choice ch join column_def c on c.id = ch.column_id
      where c.facet_id = facet('ticket') and c.pg_name = 'priority' and ch.label = p_label $f$;
create function pg_temp.assignee_column() returns int language sql as
  $f$ select id from column_def where facet_id = facet('ticket') and role = 'assignee' $f$;
create function pg_temp.put(p_k text, p_id uuid) returns void language sql as
  'insert into p2 values (p_k, p_id) on conflict (k) do update set id = excluded.id';

-- A space "Team" with its own rights: alice administers, bob and carol may comment (3),
-- dave has nothing. erin may write. Tickets are made in Home, where everyone may write.
do $$
declare
  team uuid := space_create('Team', (select home from ctx));
  g    uuid := principal_create('group', 'reviewers');
begin
  perform pg_temp.put('alice', (select admin from ctx));
  perform pg_temp.put('bob',   (select bob from ctx2));
  perform pg_temp.put('carol', (select carol from ctx4));
  perform pg_temp.put('dave',  principal_create('user', 'dave'));
  perform pg_temp.put('erin',  principal_create('user', 'erin'));
  perform pg_temp.put('home',  (select home from ctx));
  perform pg_temp.put('team',  team);
  perform pg_temp.put('reviewers', g);
  perform acl_override(team);
  perform acl_set_inherits(team, false);
  perform acl_grant(team, pg_temp.g('alice'), 15);
  perform acl_grant(team, pg_temp.g('bob'),   3);
  perform acl_grant(team, pg_temp.g('carol'), 3);
  perform acl_grant(team, pg_temp.g('erin'),  7);
  perform group_set_member(g, pg_temp.g('carol'), true);
  perform group_set_member(g, pg_temp.g('dave'),  true);
  -- A document only the master and alice, who administers Home around it, can read.
  perform pg_temp.put('vault', space_create('Vault', (select home from ctx)));
  perform acl_override(pg_temp.g('vault'));
  perform acl_set_inherits(pg_temp.g('vault'), false);
  perform pg_temp.put('secret', document_create(pg_temp.g('vault'), 'Top secret'));
end $$;

set local role app_user;

-- 25. Catalog and navigation view.
select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$ begin
  assert (select count(*) from facet_def
          where is_system and name in ('channel', 'message', 'ticket', 'file', 'view')) = 5,
    'the five new facets must be registered';
  assert (select pg_table from facet_def where name = 'view') = 'saved_view', 'view facet table';
  assert (select count(*) from column_def where facet_id = facet('message')) = 0,
    'messages have no logged columns';
  assert (select string_agg(coalesce(role, '-'), ',' order by id) from column_def
          where facet_id = facet('ticket')) = 'title,body,assignee,-,due', 'ticket column roles';
  assert (select target_facet from column_def where facet_id = facet('ticket') and name = 'Assignee')
       = facet('principal'), 'the assignee is a relation to principals';
  assert (select string_agg(column_name, ',' order by ordinal_position)
          from information_schema.columns where table_name = 'node')
       = 'id,container_id,facet,title,workflow_id,state_id,created_by,created_at,deleted_at,updated_at,updated_by,position',
    'the node view must keep its columns';
  assert not exists (select 1 from node where title = 'Direct messages'),
    'the space of direct channels is nobody''s';
end $$;

-- 26. Channels: creating one needs write.
do $$ begin
  perform pg_temp.put('chan', channel_create(pg_temp.g('team'), 'general'));
  perform pg_temp.put('teamdoc', document_create(pg_temp.g('team'), 'Team notes'));
  assert (select title from node where id = pg_temp.g('chan')) = 'general', 'channel missing in node';
  begin
    perform channel_create(pg_temp.g('chan'), 'nested');
    assert false, 'a channel outside a space was accepted';
  exception when raise_exception then null;
  end;
end $$;

select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  n int;
  m uuid;
  r uuid;
begin
  assert my_rights(pg_temp.g('chan')) = 3, 'bob may comment in Team, no more';
  begin
    perform channel_create(pg_temp.g('team'), 'bobs');
    assert false, 'channel_create without write was accepted';
  exception when insufficient_privilege then null;
  end;
  update channel set topic = 'x' where object_id = pg_temp.g('chan');
  get diagnostics n = row_count;
  assert n = 0, 'a commenter changed the channel';

  -- 27. Posting needs comment, not write. The row is like one made by object_create.
  m := message_post(pg_temp.g('chan'), '{"type":"doc"}', 'Hello team',
         array[pg_temp.g('carol'), pg_temp.g('dave'), pg_temp.g('bob'), pg_temp.g('reviewers'),
               pg_temp.g('secret'), pg_temp.g('teamdoc')]);
  perform pg_temp.put('m1', m);
  assert (select acl_id from object where id = m) = (select acl_id from object where id = pg_temp.g('chan')),
    'a message has its container''s acl';
  assert (select created_by from object where id = m) = pg_temp.g('bob'), 'creator from actor()';
  assert (select workflow_id from object where id = m) is null, 'messages have no workflow';
  assert (select count(*) from op where object_id = m and kind = 'create') = 1, 'one create entry';
  assert (select count(*) from op where object_id = m) = 1, 'messages are not logged per field';
  assert not exists (select 1 from node where id = m), 'messages stay out of the node view';

  -- Mention edges: only to what the writer can read; no column.
  assert (select count(*) from edge where src = m and kind = 'mention' and src_column is null) = 5,
    'mention edges: carol, dave, bob, reviewers, team notes';
  assert not exists (select 1 from edge where src = m and dst = pg_temp.g('secret')),
    'an unreadable target must be skipped';

  -- Threads are one level deep.
  r := message_post(m, '{"type":"doc"}', 'A reply');
  perform pg_temp.put('r1', r);
  begin
    perform message_post(r, '{"type":"doc"}', 'A reply to a reply');
    assert false, 'a second thread level was accepted';
  exception when raise_exception then null;
  end;

  -- The message table is written by the functions only.
  begin
    update message set body = 'changed' where object_id = m;
    assert false, 'direct update of a message was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    perform message_post(pg_temp.g('team'), '{"type":"doc"}', 'Into a space');
    assert false, 'a message in a space was accepted';
  exception when raise_exception then null;
  end;
end $$;

-- Without the comment right: refused, for a readable and an unreadable container alike.
select set_config('app.principal', pg_temp.g('dave')::text, true);
do $$ begin
  begin
    perform message_post(pg_temp.g('chan'), '{"type":"doc"}', 'Intruder');
    assert false, 'post without rights was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    perform message_post((select rodoc from ctx3), '{"type":"doc"}', 'Read-only comment');
    assert false, 'post with read but without comment was accepted';
  exception when insufficient_privilege then null;
  end;
  assert not exists (select 1 from message), 'dave must not see Team messages';
end $$;

-- 28. Notifications for mentions: carol (mentioned and member of the group) once; never the
-- actor (bob), never someone who cannot read the message (dave). A top-level channel
-- message notifies nobody else.
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  assert (select count(*) from notification) = 1, 'carol must have exactly one notification';
  assert (select kind || ' ' || (actor = pg_temp.g('bob'))::text || ' ' || (object_id = pg_temp.g('m1'))::text
          from notification) = 'mention true true', 'wrong notification';
  -- Rows are private; only read_at can be changed.
  update notification set read_at = now();
  assert (select count(*) from notification where read_at is not null) = 1, 'mark read failed';
  begin
    update notification set kind = 'reply';
    assert false, 'a notification was rewritten';
  exception when insufficient_privilege then null;
  end;
  begin
    insert into notification (principal_id, object_id, kind, actor)
      values (pg_temp.g('carol'), pg_temp.g('m1'), 'mention', pg_temp.g('carol'));
    assert false, 'a notification was forged';
  exception when insufficient_privilege then null;
  end;

  -- 29. Author-only edit.
  begin
    perform message_edit(pg_temp.g('m1'), '{"type":"doc"}', 'Hijacked');
    assert false, 'edit by another user was accepted';
  exception when insufficient_privilege then null;
  end;
  -- A commenter who is neither author nor admin cannot delete.
  begin
    perform message_delete(pg_temp.g('m1'));
    assert false, 'delete by another commenter was accepted';
  exception when insufficient_privilege then null;
  end;
  -- carol answers in the thread: bob (author of the parent and of the first reply) is told.
  perform pg_temp.put('r2', message_post(pg_temp.g('m1'), '{"type":"doc"}', 'Second reply'));
  -- A comment on a document: its creator (alice) is told.
  perform pg_temp.put('c1', message_post(pg_temp.g('teamdoc'), '{"type":"doc"}', 'A comment'));
end $$;

select set_config('app.principal', pg_temp.g('dave')::text, true);
do $$ begin
  assert (select count(*) from notification) = 0, 'dave cannot read the message: no notification';
end $$;

select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  assert (select count(*) from notification) = 1, 'bob: one reply notification, none for his own posts';
  assert (select kind from notification where object_id = pg_temp.g('r2')) = 'reply', 'bob must hear of the reply';
  -- bob comments on the document too: alice (creator) and carol (earlier comment) are told.
  perform pg_temp.put('c2', message_post(pg_temp.g('teamdoc'), '{"type":"doc"}', 'Another comment'));

  perform message_edit(pg_temp.g('m1'), '{"type":"doc","v":2}', 'Hello team, edited', array[pg_temp.g('carol')]);
  assert (select edited_at is not null and body = 'Hello team, edited' from message where object_id = pg_temp.g('m1')),
    'edit not stored';
  assert (select count(*) from op where object_id = pg_temp.g('m1') and kind = 'set'
          and old is null and new is null) = 1, 'an edit writes one set entry without payload';
  assert (select count(*) from edge where src = pg_temp.g('m1') and kind = 'mention') = 1,
    'stale mention edges must go';

  -- 30. A message cannot be moved, deleted or restored like other objects, even with rights.
  begin
    perform object_delete(pg_temp.g('m1'));
    assert false, 'object_delete on a message was accepted';
  -- Refused as a message for whoever can write here, as not permitted for the others.
  exception when raise_exception or insufficient_privilege then null;
  end;
end $$;

select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  assert (select count(*) from notification) = 2,
    'carol: the mention and bob''s comment after hers (not a second mention by the edit)';
  assert exists (select 1 from notification where kind = 'reply' and object_id = pg_temp.g('c2')),
    'carol must hear of the later comment';
end $$;

select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$ begin
  assert (select count(*) from notification where kind = 'reply') = 2,
    'alice created the document: told of both comments';
  assert (select count(*) from notification) = 2, 'alice was not mentioned';
  -- alice administers Team: she may delete bob's reply, and the message cannot get its own acl.
  perform message_delete(pg_temp.g('r1'));
  assert (select deleted_at is not null from object where id = pg_temp.g('r1')), 'admin delete failed';
  begin
    perform acl_override(pg_temp.g('m1'));
    assert false, 'a message became an override point';
  exception when raise_exception then null;
  end;
  begin
    perform object_move(pg_temp.g('m1'), pg_temp.g('teamdoc'));
    assert false, 'a message was moved';
  exception when raise_exception then null;
  end;
  begin
    perform object_restore(pg_temp.g('r1'));
    assert false, 'a message was restored on its own';
  exception when raise_exception then null;
  end;
end $$;

-- The author deletes their own message; replies go with it, under one timestamp.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  perform message_delete(pg_temp.g('m1'));
  assert (select count(distinct deleted_at) from object where id in (pg_temp.g('m1'), pg_temp.g('r2'))) = 1,
    'replies must be deleted with their message';
end $$;

-- 31. Deleting a channel takes its messages; restoring it brings back exactly those.
select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$
declare
  ch uuid := channel_create(pg_temp.g('team'), 'short-lived');
  a  uuid := message_post(ch, '{"type":"doc"}', 'stays');
  b  uuid := message_post(ch, '{"type":"doc"}', 'deleted before');
begin
  perform message_delete(b);
  perform object_delete(ch);
  assert (select deleted_at is not null from object where id = a), 'channel delete must cascade';
  perform object_restore(ch);
  assert (select deleted_at is null from object where id = a), 'message not restored with its channel';
  assert (select deleted_at is not null from object where id = b), 'an earlier deletion must stay';
end $$;

-- 32. Read markers are private.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  insert into read_marker (principal_id, container_id, last_read_at)
    values (pg_temp.g('bob'), pg_temp.g('chan'), now());
  begin
    insert into read_marker (principal_id, container_id, last_read_at)
      values (pg_temp.g('carol'), pg_temp.g('chan'), now());
    assert false, 'a read marker for someone else was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  assert (select count(*) from read_marker) = 0, 'read markers of others are visible';
end $$;

-- 33. Direct messages: one channel per pair, rights 7 for exactly the two, owned by nobody.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  d uuid := dm_open(pg_temp.g('carol'));
begin
  perform pg_temp.put('dm', d);
  assert my_rights(d) = 7, 'a participant has read, comment and write, not admin';
  assert (select count(*) from dm_list()) = 1
     and (select other_name from dm_list()) = 'carol', 'dm_list must name the other side';
  perform message_post(d, '{"type":"doc"}', 'psst');
  begin
    perform dm_open(pg_temp.g('bob'));
    assert false, 'a direct conversation with oneself was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform dm_open(pg_temp.g('reviewers'));
    assert false, 'a direct conversation with a group was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform acl_grant(d, pg_temp.g('dave'), 1);
    assert false, 'a participant shared a direct conversation';
  exception when insufficient_privilege then null;
  end;
  begin
    perform object_delete(d);
    assert false, 'a direct conversation was deleted';
  exception when raise_exception then null;
  end;
  begin
    update channel set name = 'renamed' where object_id = d;
    assert false, 'a direct conversation was renamed';
  exception when raise_exception then null;
  end;
  begin
    update channel set is_direct = false where object_id = d;
    assert false, 'a direct conversation was made public';
  exception when raise_exception then null;
  end;
end $$;
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  assert dm_open(pg_temp.g('bob')) = pg_temp.g('dm'), 'both sides must get the same channel';
  assert (select count(*) from message m join object o on o.id = m.object_id
          where o.container_id = pg_temp.g('dm')) = 1, 'carol must read the direct message';
end $$;
select set_config('app.principal', pg_temp.g('erin')::text, true);
do $$ begin
  assert my_rights(pg_temp.g('dm')) = 0, 'a third user has no rights on the direct channel';
  assert not exists (select 1 from object where id = pg_temp.g('dm')), 'a third user sees the channel';
  assert not exists (select 1 from node where facet = 'channel' and id = pg_temp.g('dm')), 'leak in node';
  assert (select count(*) from dm_list()) = 0, 'dm_list leaks';
  assert not exists (select 1 from message where body = 'psst'), 'a third user reads the message';
end $$;

-- 34. Tickets: unique numbers, a fixed number, the workflow, the description, assignment.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  t1 uuid := ticket_create(pg_temp.g('home'), 'First ticket');
  t2 uuid := ticket_create(pg_temp.g('home'), 'Second ticket');
  col int := (select id from column_def where facet_id = facet('ticket') and name = 'Description');
begin
  perform pg_temp.put('t1', t1);
  perform pg_temp.put('t2', t2);
  assert (select count(distinct number) from ticket where object_id in (t1, t2)) = 2, 'numbers must differ';
  assert (select s.name from object o join workflow_state s
            on s.workflow_id = o.workflow_id and s.id = o.state_id where o.id = t1) = 'open',
    'a ticket starts in the initial state of the ticket workflow';
  assert (select title from node where id = t1) = 'First ticket', 'ticket missing in node';
  begin
    update ticket set number = number + 100 where object_id = t1;
    assert false, 'a ticket number was changed';
  exception when raise_exception then null;
  end;
  begin
    update ticket set description = 'typed directly' where object_id = t1;
    assert false, 'a direct write to the description was accepted';
  exception when raise_exception then null;
  end;
  perform richtext_save(t1, col, '\x0102'::bytea, 'Saved through the function');
  assert (select description from ticket where object_id = t1) = 'Saved through the function',
    'richtext_save must write the description';
  update ticket set priority = pg_temp.priority('high'), due = date '2027-01-31' where object_id = t1;
  begin
    update ticket set priority = 2147483647 where object_id = t1;
    assert false, 'an unknown priority was accepted';
  exception when foreign_key_violation then null;
  end;
  begin
    perform object_set_state(t1, 'on hold');
    assert false, 'open -> on hold was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform ticket_create(pg_temp.g('teamdoc'), 'In a document');
    assert false, 'a ticket outside a space was accepted';
  exception when raise_exception or insufficient_privilege then null;
  end;
  begin
    perform ticket_create(pg_temp.g('team'), 'Without write');
    assert false, 'ticket_create without write was accepted';
  exception when insufficient_privilege then null;
  end;

  -- Assignment: the relation edge exists and the assignee is told.
  perform relation_set(t1, pg_temp.assignee_column(), array[pg_temp.g('carol')]);
  assert exists (select 1 from edge where src = t1 and dst = pg_temp.g('carol') and kind = 'relation'),
    'the assignee edge is missing';
end $$;
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  assert exists (select 1 from notification where kind = 'assigned' and object_id = pg_temp.g('t1')
                 and actor = pg_temp.g('bob')), 'the assignee was not notified';
  -- A state change tells the creator (bob) and the assignee, but not the actor (carol).
  perform object_set_state(pg_temp.g('t1'), 'in progress');
  perform object_set_state(pg_temp.g('t1'), 'on hold');
  assert not exists (select 1 from notification where kind = 'state'), 'the actor was notified';
  perform relation_set(pg_temp.g('t2'), pg_temp.assignee_column(), array[pg_temp.g('carol')]);
  assert (select count(*) from notification where kind = 'assigned') = 1, 'assigning oneself notifies nobody';
end $$;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  assert (select count(*) from notification where kind = 'state' and object_id = pg_temp.g('t1')) = 2,
    'the creator must hear of both state changes';
end $$;

-- The master adds a column to tickets; it is an ordinary, editable column.
select set_config('app.principal', system_principal()::text, true);
do $$ begin
  perform facet_add_column(facet('ticket'), 'Estimate', 'integer');
end $$;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  pg text := (select pg_name from column_def where facet_id = facet('ticket') and name = 'Estimate');
begin
  execute format('update ticket set %I = 5 where object_id = $1', pg) using pg_temp.g('t1');
  assert exists (select 1 from op o join column_def c on c.id = o.column_id
                 where o.object_id = pg_temp.g('t1') and c.name = 'Estimate' and o.new = '5'),
    'a master-added ticket column must be editable and logged';
  begin
    perform facet_add_column(facet('ticket'), 'Nope', 'text');
    assert false, 'a user added a ticket column';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 35. Files: write on the container, or comment on one's own message.
do $$
declare
  own   uuid := message_post(pg_temp.g('chan'), '{"type":"doc"}', 'With attachment');
  f     uuid;
  h     bytea := sha256('content');
begin
  perform pg_temp.put('own', own);
  f := file_create(own, 'notes.txt', 'text/plain', 7, h);
  perform pg_temp.put('file', f);
  assert (select title from node where id = f) = 'notes.txt', 'file missing in node';
  assert (select acl_id from object where id = f) = (select acl_id from object where id = own), 'file acl';
  begin
    perform file_create(pg_temp.g('teamdoc'), 'x.txt', 'text/plain', 1, h);
    assert false, 'a commenter attached a file to a document';
  exception when insufficient_privilege then null;
  end;
  begin
    perform file_create(pg_temp.g('c1'), 'x.txt', 'text/plain', 1, h);
    assert false, 'a file was attached to someone else''s message';
  exception when insufficient_privilege then null;
  end;
  begin
    perform file_create(pg_temp.g('home'), 'x.txt', 'text/plain', 1, '\x00'::bytea);
    assert false, 'a hash of the wrong length was accepted';
  exception when check_violation then null;
  end;
  begin
    update file set name = 'renamed' where object_id = f;
    assert false, 'direct update of a file was accepted';
  exception when insufficient_privilege then null;
  end;
  perform pg_temp.put('homefile', file_create(pg_temp.g('home'), 'home.txt', 'text/plain', 7, h));
end $$;
select set_config('app.principal', pg_temp.g('dave')::text, true);
do $$ begin
  assert not exists (select 1 from file where object_id = pg_temp.g('file')), 'file rights must follow the container';
  assert exists (select 1 from file where object_id = pg_temp.g('homefile')), 'dave reads Home';
end $$;

-- 36. Saved views: write on the container, read on the source, a matching source facet.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  tb uuid := (select c.t from ctx5 c);
  rf int  := (select row_facet from datatable where object_id = (select c.t from ctx5 c));
  v  uuid;
begin
  v := view_create(tb, 'By title', tb, rf, 'grid', '{"sorts": []}');
  perform pg_temp.put('view', v);
  assert (select title from node where id = v) = 'By title', 'view missing in node';
  perform view_create(pg_temp.g('home'), 'Board', pg_temp.g('home'), facet('ticket'), 'board', '{}');
  begin
    perform view_create(tb, 'Wrong facet', tb, facet('ticket'), 'grid', '{}');
    assert false, 'a view with a foreign source facet was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform view_create(tb, 'Unreadable source', pg_temp.g('secret'), rf, 'grid', '{}');
    assert false, 'a view on an unreadable source was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    perform view_create(pg_temp.g('team'), 'No write', tb, rf, 'grid', '{}');
    assert false, 'view_create without write on the container was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    perform view_create(tb, 'Bad renderer', tb, rf, 'pivot', '{}');
    assert false, 'an unknown renderer was accepted';
  exception when check_violation then null;
  end;
  perform view_update(v, 'By title (chart)', 'chart', '{"chart": {"type": "bar"}}');
  assert (select renderer from saved_view where object_id = v) = 'chart', 'view_update failed';
  begin
    update saved_view set name = 'direct' where object_id = v;
    assert false, 'direct update of a view was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;
select set_config('app.principal', pg_temp.g('dave')::text, true);
do $$ begin
  -- dave reads Home (and the view) but the read-only policy document is the model here:
  begin
    perform view_update((select v.object_id from saved_view v
                         join object o on o.id = v.object_id limit 1), 'x', 'grid', '{}');
  exception when insufficient_privilege then
    assert false, 'dave writes in Home and may change the view';
  end;
  begin
    perform view_update(pg_temp.g('teamdoc'), 'x', 'grid', '{}');
    assert false, 'view_update on something else was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 37. Rich text with references: exactly the given edges, stale ones removed, unreadable
-- targets skipped, mentioned people notified once.
select set_config('app.principal', pg_temp.g('erin')::text, true);
do $$
declare
  d   uuid := document_create(pg_temp.g('team'), 'Minutes');
  col int  := (select id from column_def where facet_id = facet('document') and name = 'Body');
begin
  perform pg_temp.put('minutes', d);
  perform richtext_save_refs(d, col, '\x0102'::bytea, 'Minutes text',
    array[pg_temp.g('bob'), pg_temp.g('teamdoc'), pg_temp.g('dm')], array[pg_temp.g('view'), pg_temp.g('secret')]);
  assert (select body from document where object_id = d) = 'Minutes text', 'the text must be saved too';
  assert (select count(*) from edge where src = d and kind = 'mention' and src_column = col) = 2,
    'mention edges: bob and the team notes (not the unreadable direct channel)';
  assert (select count(*) from edge where src = d and kind = 'embed' and src_column = col) = 1,
    'embed edges: the view (not the unreadable document)';
  perform richtext_save_refs(d, col, '\x0103'::bytea, 'Minutes text 2',
    array[pg_temp.g('bob'), pg_temp.g('carol')], '{}');
  assert (select string_agg(p.name, ',' order by p.name) from edge e join principal p on p.object_id = e.dst
          where e.src = d and e.kind = 'mention') = 'bob,carol', 'edges must be replaced';
  assert not exists (select 1 from edge where src = d and kind = 'embed'), 'stale embed edge';
end $$;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  assert (select count(*) from notification where kind = 'mention' and object_id = pg_temp.g('minutes')) = 1,
    'a mention that stays is notified once';
  begin
    perform richtext_save_refs(pg_temp.g('minutes'),
      (select id from column_def where facet_id = facet('document') and name = 'Body'),
      ''::bytea, 'x', '{}', '{}');
    assert false, 'save with references without write was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 38. Make an X from this: every supported pair, a forked body, the edge, rights at both ends.
select set_config('app.principal', pg_temp.g('erin')::text, true);
do $$
declare
  col  int := (select id from column_def where facet_id = facet('document') and name = 'Body');
  dcol int := (select id from column_def where facet_id = facet('ticket') and name = 'Description');
  msg  uuid := message_post(pg_temp.g('chan'), '{"type":"doc"}', E'Printer is broken\nSecond floor, since Monday.');
  k    uuid;
  d    uuid;
  k2   uuid;
  d2   uuid;
  k3   uuid;
  r    uuid;
begin
  -- message -> ticket: the first line is the title, the text the description, no state.
  k := object_derive(msg, facet('ticket'), pg_temp.g('home'));
  assert (select title from ticket where object_id = k) = 'Printer is broken', 'title from the first line';
  assert (select description from ticket where object_id = k) like '%Second floor%', 'projection copied';
  assert not exists (select 1 from richtext_state where object_id = k), 'a message has no state to copy';
  assert exists (select 1 from edge where src = k and dst = msg and kind = 'derived'), 'derived edge';
  assert exists (select 1 from op where object_id = msg and kind = 'derive' and new = to_jsonb(k)),
    'the source must log what was made from it';
  -- message -> document
  d := object_derive(msg, facet('document'), pg_temp.g('home'));
  assert (select title from document where object_id = d) = 'Printer is broken', 'document title';
  -- document -> ticket: state and projection are copied; the copy is independent.
  k2 := object_derive(pg_temp.g('minutes'), facet('ticket'), pg_temp.g('home'));
  assert (select title from ticket where object_id = k2) = 'Minutes', 'title from the document';
  assert (select state from richtext_state where object_id = k2 and column_id = dcol) = '\x0103'::bytea,
    'the stored state must be copied';
  perform richtext_save(k2, dcol, '\x09'::bytea, 'Changed copy');
  assert (select state from richtext_state where object_id = pg_temp.g('minutes') and column_id = col)
       = '\x0103'::bytea
     and (select body from document where object_id = pg_temp.g('minutes')) = 'Minutes text 2',
    'the source must be untouched by changes to the copy';
  -- ticket -> document
  d2 := object_derive(k2, facet('document'), pg_temp.g('home'));
  assert (select body from document where object_id = d2) = 'Changed copy', 'ticket to document';
  assert (select state from richtext_state where object_id = d2 and column_id = col) = '\x09'::bytea,
    'ticket to document: state';
  -- table row -> ticket: the primary column is the title.
  r := row_create((select t from ctx5), '{"Title": "Row to follow up"}');
  k3 := object_derive(r, facet('ticket'), pg_temp.g('home'));
  assert (select title from ticket where object_id = k3) = 'Row to follow up', 'title from the primary column';
  assert (select count(*) from edge where kind = 'derived' and dst in (msg, pg_temp.g('minutes'), k2, r)) = 5,
    'five derived edges';

  -- Unsupported pair.
  begin
    perform object_derive(pg_temp.g('minutes'), facet('document'), pg_temp.g('home'));
    assert false, 'document to document was accepted';
  exception when raise_exception then null;
  end;
  -- Rights: read on the source, write on the container.
  begin
    perform object_derive(pg_temp.g('secret'), facet('ticket'), pg_temp.g('home'));
    assert false, 'derive from an unreadable source was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    perform object_derive(msg, facet('ticket'), pg_temp.g('vault'));
    assert false, 'derive into a container without write was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 39. Workflows: only the master saves; states in use stay; changes are not retroactive.
do $$ begin
  begin
    perform workflow_save('{"name": "mine", "states": [{"name": "a", "category": "open", "initial": true}]}');
    assert false, 'a user saved a workflow';
  exception when insufficient_privilege then null;
  end;
  begin
    perform facet_set_workflow(facet('ticket'), null);
    assert false, 'a user changed the default workflow of tickets';
  exception when insufficient_privilege then null;
  end;
  begin
    perform container_workflow_set(pg_temp.g('team'), facet('ticket'), null);
    assert false, 'a writer overrode a workflow';
  exception when insufficient_privilege then null;
  end;
end $$;

reset role;   -- the owner: the direct write below must be stopped by the trigger, not by a grant
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  twf  int := (select workflow_id from facet_def where name = 'ticket');
  wf   int;
  old  uuid := pg_temp.g('t1');      -- in "on hold"
  nt   uuid;
  space uuid;
begin
  assert (select string_agg(name, ',' order by position) from workflow_state where workflow_id = twf)
       = 'open,in progress,on hold,closed', 'the seeded ticket workflow';
  assert (select count(*) from workflow_transition where workflow_id = twf) = 6, 'six seeded transitions';

  -- A state in use cannot be removed.
  begin
    perform workflow_save(jsonb_build_object('id', twf, 'name', 'ticket', 'states', jsonb_build_array(
      jsonb_build_object('id', 1, 'name', 'open', 'category', 'open', 'initial', true),
      jsonb_build_object('id', 2, 'name', 'in progress', 'category', 'active'),
      jsonb_build_object('id', 4, 'name', 'closed', 'category', 'done'))));
    assert false, 'a state in use was removed';
  exception when raise_exception then null;
  end;
  begin
    perform workflow_save(jsonb_build_object('id', twf, 'name', 'ticket', 'states', jsonb_build_array(
      jsonb_build_object('id', 1, 'name', 'open', 'category', 'open'))));
    assert false, 'a workflow without an initial state was accepted';
  exception when raise_exception then null;
  end;

  -- Add a state, reorder, rename, replace the transitions.
  perform workflow_save(jsonb_build_object('id', twf, 'name', 'ticket', 'states', jsonb_build_array(
      jsonb_build_object('id', 1, 'name', 'new', 'category', 'open', 'initial', true),
      jsonb_build_object('name', 'triage', 'category', 'open'),
      jsonb_build_object('id', 2, 'name', 'in progress', 'category', 'active'),
      jsonb_build_object('id', 3, 'name', 'on hold', 'category', 'active'),
      jsonb_build_object('id', 4, 'name', 'closed', 'category', 'done')),
    'transitions', jsonb_build_array(
      jsonb_build_object('from', 'new', 'to', 'triage'),
      jsonb_build_object('from', 'triage', 'to', 'in progress', 'right', 8),
      jsonb_build_object('from', 'on hold', 'to', 'closed'))));
  assert (select string_agg(name, ',' order by position) from workflow_state where workflow_id = twf)
       = 'new,triage,in progress,on hold,closed', 'states must be saved in the given order';
  assert (select id from workflow_state where workflow_id = twf and name = 'triage') = 5, 'a new state gets a new id';
  assert (select count(*) from workflow_transition where workflow_id = twf) = 3, 'transitions are replaced';
  assert (select required_right from workflow_transition t join workflow_state s
            on s.workflow_id = t.workflow_id and s.id = t.from_state
          where t.workflow_id = twf and s.name = 'triage') = 8, 'the required right is stored';
  begin
    perform workflow_save(jsonb_build_object('id', twf, 'name', 'ticket', 'states', jsonb_build_array(
      jsonb_build_object('id', 1, 'name', 'new', 'category', 'open', 'initial', true)),
      'transitions', jsonb_build_array(jsonb_build_object('from', 'new', 'to', 'nowhere'))));
    assert false, 'a transition to an unknown state was accepted';
  exception when raise_exception then null;
  end;

  -- A new workflow as the default for tickets: only tickets created from now on use it.
  wf := workflow_save('{"name": "simple", "states": [
          {"name": "todo", "category": "open", "initial": true},
          {"name": "done", "category": "done"}],
        "transitions": [{"from": "todo", "to": "done"}, {"from": "done", "to": "todo"}]}');
  perform facet_set_workflow(facet('ticket'), wf);
  nt := ticket_create(pg_temp.g('home'), 'After the change');
  assert (select workflow_id from object where id = nt) = wf, 'the new default applies to new tickets';
  assert (select workflow_id from object where id = old) = twf, 'existing tickets keep their workflow';
  begin
    update object set workflow_id = wf, state_id = 1 where id = old;
    assert false, 'an object changed its workflow';
  exception when raise_exception then null;
  end;

  -- An override in a space wins over the default, again for new objects only.
  space := space_create('Support', pg_temp.g('home'));
  perform container_workflow_set(space, facet('ticket'), twf);
  nt := ticket_create(space, 'In Support');
  assert (select workflow_id from object where id = nt) = twf, 'an override must win';
  perform container_workflow_set(space, facet('ticket'), null);
  nt := ticket_create(space, 'After removal');
  assert (select workflow_id from object where id = nt) = wf,
    'a removed override falls back to the default';
  begin
    perform facet_set_workflow(facet('channel'), wf);
    assert false, 'a workflow for channels was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform container_workflow_set(pg_temp.g('teamdoc'), facet('ticket'), wf);
    assert false, 'an override outside a space was accepted';
  exception when raise_exception then null;
  end;
  perform facet_set_workflow(facet('ticket'), twf);
end $$;

-- The owner of a table sets its workflow; another writer does not.
set local role app_user;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  rf int := (select row_facet from datatable where object_id = (select t from ctx5));
  wf int := (select id from workflow where name = 'simple');
  r  uuid;
begin
  perform facet_set_workflow(rf, wf);
  r := row_create((select t from ctx5), '{"Title": "With a state"}');
  assert (select state_id from object where id = r) is not null, 'rows of a table with a workflow have a state';
end $$;
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$ begin
  begin
    perform facet_set_workflow((select row_facet from datatable where object_id = (select t from ctx5)), null);
    assert false, 'a writer who does not own the table changed its workflow';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 40. The full-text index expressions are usable.
select set_config('app.principal', pg_temp.g('erin')::text, true);
do $$ begin
  assert exists (select 1 from message
                 where to_tsvector('simple', body) @@ websearch_to_tsquery('simple', 'printer')),
    'message search found nothing';
  assert exists (select 1 from ticket
                 where to_tsvector('simple', title || ' ' || description)
                       @@ websearch_to_tsquery('simple', 'printer floor')),
    'ticket search found nothing';
end $$;

-- 41. The internal helpers are not callable by the application role.
do $$ begin
  begin
    perform notification_add(array[pg_temp.g('bob')], pg_temp.g('t1'), 'mention');
    assert false, 'notification_add is callable';
  exception when insufficient_privilege then null;
  end;
  begin
    perform object_create(facet('message'), pg_temp.g('chan'), null, 0);
    assert false, 'object_create is callable';
  exception when insufficient_privilege then null;
  end;
  begin
    perform refs_replace(pg_temp.g('minutes'), null, 'mention', array[pg_temp.g('bob')]);
    assert false, 'refs_replace is callable';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 42. The member count of a channel: for its readers only, and without the master.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  assert reader_count(pg_temp.g('chan')) = 4,
    format('Team has four people, counted %s', reader_count(pg_temp.g('chan')));
end $$;
select set_config('app.principal', pg_temp.g('dave')::text, true);
do $$ begin
  begin
    perform reader_count(pg_temp.g('chan'));
    assert false, 'someone outside the channel learned its member count';
  exception when insufficient_privilege then null;
  end;
end $$;

-- ===========================================================================
-- Schema v2: master-row title and order, relations as rows, choices, file columns,
-- the rights function, partitions, who deleted
-- ===========================================================================

-- 42. Title, last change and order live on the master row.
reset role;
set local role app_user;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  d uuid := document_create(pg_temp.g('home'), 'First title');
  t uuid := datatable_create(pg_temp.g('home'), 'Parts');
  name_col int;
  r     uuid;
  other uuid;
begin
  perform pg_temp.put('v2doc', d);
  perform pg_temp.put('v2table', t);
  assert (select title from object where id = d) = 'First title', 'title not copied on create';
  update document set title = 'Second title' where object_id = d;
  assert (select title = 'Second title' and updated_by = pg_temp.g('bob') from object where id = d),
    'title or updated_by not maintained';
  assert (select title from node where id = d) = 'Second title', 'node must read the master title';
  assert (select title from object where id = t) = 'Parts', 'table title';

  name_col := datatable_add_column(t, 'Name', 'text');
  assert (select role from column_def where id = name_col) = 'title',
    'the first text column of a table must be its title';
  perform datatable_add_column(t, 'Code', 'text');
  r := row_create(t, '{"Name": "Bolt", "Code": "B-1"}');
  perform pg_temp.put('v2row', r);
  assert (select title from object where id = r) = 'Bolt', 'row title';

  perform facet_drop_column(name_col);
  assert (select title from object where id = r) = 'B-1', 'title not promoted after the drop';

  other := row_create(t, '{"Code": "A-0"}');
  assert (select position from object where id = other) > (select position from object where id = r),
    'new objects go last';
  perform object_reorder(other, (select position from object where id = r) - 1);
  assert (select array_agg(title order by position) from object where container_id = t)
       = array['A-0', 'B-1'], 'reorder';
  begin
    perform object_reorder(pg_temp.g('teamdoc'), 1);
    assert false, 'reorder without write was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

-- 43. Relations are rows in "edge": lists, order, single values, target checks.
do $$
declare
  t    uuid := pg_temp.g('v2table');
  f    int  := (select row_facet from datatable where object_id = pg_temp.g('v2table'));
  sup  uuid := datatable_create(pg_temp.g('home'), 'Suppliers');
  r    uuid := pg_temp.g('v2row');
  s1 uuid; s2 uuid; s3 uuid;
  many int; one int;
  arr  uuid[];
begin
  perform pg_temp.put('v2sup', sup);
  perform datatable_add_column(sup, 'Name', 'text');
  s1 := row_create(sup, '{"Name": "S1"}');
  s2 := row_create(sup, '{"Name": "S2"}');
  s3 := row_create(sup, '{"Name": "S3"}');
  perform pg_temp.put('s1', s1); perform pg_temp.put('s3', s3);
  many := datatable_add_column(t, 'Suppliers', 'relation', sup, true);
  one  := datatable_add_column(t, 'Main supplier', 'relation', sup);
  assert not exists (select 1 from information_schema.columns
                     where table_name = 'row_' || f and column_name = 'c_' || many),
    'a relation column must not be a physical column';

  perform relation_set(r, many, array[s2, s1, s2]);
  assert (select array_agg(dst order by position) from edge where src = r and src_column = many)
       = array[s2, s1], 'order and duplicates';
  execute format('select "Suppliers" from %I where object_id = $1', 'v_row_' || f) into arr using r;
  assert arr = array[s2, s1], 'the view must show the list in order';
  assert exists (select 1 from op where object_id = r and column_id = many and kind = 'set'
                 and new = to_jsonb(array[s2, s1])), 'relation change not logged';

  perform relation_set(r, one, array[s3]);
  begin
    perform relation_set(r, one, array[s1, s2]);
    assert false, 'two values in a single relation were accepted';
  exception when raise_exception then null;
  end;
  begin
    perform relation_set(r, many, array[pg_temp.g('v2doc')]);
    assert false, 'a target of the wrong kind was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform relation_set(r, many, array[gen_random_uuid()]);
    assert false, 'an unknown target was accepted';
  exception when raise_exception then null;
  end;
  perform relation_set(r, many, '{}');
  assert not exists (select 1 from edge where src = r and src_column = many), 'clearing a relation';

  r := row_create(t, jsonb_build_object(
         'Code', 'C-2', 'Suppliers', jsonb_build_array(s1, s3), 'Main supplier', s2));
  assert (select count(*) from edge where src = r) = 3, 'relations given to row_create';
  perform pg_temp.put('v2row2', r);
end $$;

-- A target the editor cannot read stays in the list when they change it.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  s4   uuid := row_create(pg_temp.g('v2sup'), '{"Name": "Hidden"}');
  many int  := (select c.id from column_def c join datatable d on d.row_facet = c.facet_id
                where d.object_id = pg_temp.g('v2table') and c.name = 'Suppliers');
begin
  perform pg_temp.put('s4', s4);
  perform acl_override(s4);
  perform acl_set_inherits(s4, false);
  perform relation_set(pg_temp.g('v2row2'), many, array[pg_temp.g('s1'), s4]);
end $$;
set local role app_user;
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  many int := (select c.id from column_def c join datatable d on d.row_facet = c.facet_id
               where d.object_id = pg_temp.g('v2table') and c.name = 'Suppliers');
begin
  assert my_rights(pg_temp.g('s4')) = 0, 'the hidden supplier must be hidden from bob';
  perform relation_set(pg_temp.g('v2row2'), many, array[pg_temp.g('s3')]);
  assert (select array_agg(dst order by position) from edge
          where src = pg_temp.g('v2row2') and src_column = many)
       = array[pg_temp.g('s3'), pg_temp.g('s4')], 'a hidden target was dropped by an edit';
  begin
    perform relation_set(pg_temp.g('v2row2'), many, array[pg_temp.g('s4')]);
    -- naming a hidden target that is already there is not an error, and changes nothing
  end;
end $$;

-- 44. Choice columns.
do $$
declare
  f   int  := (select row_facet from datatable where object_id = pg_temp.g('v2table'));
  r   uuid := pg_temp.g('v2row');
  col int;
  a   int;
  b   int;
begin
  col := facet_add_column(f, 'Status', 'choice');
  a := choice_add(col, 'new', 'blue');
  b := choice_add(col, 'done', 'green');
  execute format('update %I set %I = $1 where object_id = $2', 'row_' || f, 'c_' || col) using a, r;
  begin
    execute format('update %I set %I = $1 where object_id = $2', 'row_' || f, 'c_' || col)
      using pg_temp.priority('high'), r;
    assert false, 'a choice of another column was accepted';
  exception when raise_exception then null;
  end;
  begin
    perform choice_remove(a);
    assert false, 'a choice in use was removed';
  exception when raise_exception then null;
  end;
  perform choice_remove(b);
  perform choice_update(a, 'fresh', 'teal', 5);
  assert (select label = 'fresh' and color = 'teal' from column_choice where id = a), 'choice update';
  begin
    perform choice_add((select id from column_def
                        where facet_id = facet('ticket') and pg_name = 'priority'), 'blocker');
    assert false, 'a user added a ticket priority';
  exception when insufficient_privilege then null;
  end;

  -- 45. A file column holds any number of files, as relations to file objects.
  col := facet_add_column(f, 'Drawings', 'file');
  assert (select multi and target_facet = facet('file') from column_def where id = col),
    'a file column is a list of files';
  perform relation_set(r, col, array[
    file_create(r, 'a.png', 'image/png', 3, decode(repeat('ab', 32), 'hex')),
    file_create(r, 'b.pdf', 'application/pdf', 4, decode(repeat('cd', 32), 'hex'))]);
  assert (select count(*) from edge where src = r and src_column = col) = 2, 'two files in one cell';

  -- 46. One rights function. The creator administers what they made.
  assert can(pg_temp.g('v2table'), 8), 'the creator must be able to administer';
end $$;
select set_config('app.principal', pg_temp.g('carol')::text, true);
do $$
declare
  col int := (select c.id from column_def c join datatable d on d.row_facet = c.facet_id
              where d.object_id = pg_temp.g('v2table') and c.name = 'Status');
begin
  assert can(pg_temp.g('v2table'), 4) and not can(pg_temp.g('v2table'), 8),
    'a writer who is not the creator must not administer';
  begin
    perform choice_add(col, 'x');
    assert false, 'a non-owner changed the choices';
  exception when insufficient_privilege then null;
  end;
end $$;
select set_config('app.principal', '', true);
do $$ begin
  assert not can(pg_temp.g('v2table'), 1), 'no principal, no rights';
end $$;

-- 47. Who deleted.
select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$ begin
  perform object_delete(pg_temp.g('v2doc'));
end $$;
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$ begin
  assert can(pg_temp.g('s4'), 8), 'the master may do everything';
  assert (select deleted_by from object where id = pg_temp.g('v2doc')) = pg_temp.g('bob'), 'deleted_by';
  perform object_restore(pg_temp.g('v2doc'));
  assert (select deleted_by is null and deleted_at is null from object where id = pg_temp.g('v2doc')),
    'restore must clear who deleted';

  -- 48. Partitions: this month exists for the log and for messages, and nothing written by
  -- this script fell into a default partition.
  assert to_regclass('op_' || to_char(now() at time zone 'utc', 'YYYY_MM')) is not null,
    'no log partition for this month';
  assert to_regclass('message_' || to_char(now() at time zone 'utc', 'YYYY_MM')) is not null,
    'no message partition for this month';
  assert (select count(*) from message) > 0, 'the script should have posted messages';
  assert (select count(*) from message_default) = 0, 'messages fell into the default partition';
  assert (select count(*) from op_default) = 0, 'log rows fell into the default partition';
  assert uuid_floor(now()) <= uuidv7() and uuidv7() < uuid_floor(now() + interval '1 minute'),
    'ids must sort by time';
  perform partitions_ensure(6);
  perform partitions_ensure(6);
  assert to_regclass('op_' || to_char((now() + interval '6 months') at time zone 'utc', 'YYYY_MM'))
         is not null, 'partitions ahead';
end $$;

-- ---------------------------------------------------------------------------
-- 04_search.sql
-- ---------------------------------------------------------------------------

-- 49. Search: word forms in German and English, titles by trigram, and the candidate
-- functions under the caller's rights.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  home uuid := (select home from ctx);
  priv uuid;
  d    uuid;
begin
  -- A space of its own that only the master reads.
  priv := space_create('Search private', home);
  perform acl_override(priv);
  perform acl_set_inherits(priv, false);
  perform pg_temp.put('s_open', document_create(home, 'Jahresabschluss', 'Die Rechnungen sind bezahlt. All invoices were paid.'));
  perform pg_temp.put('s_priv', document_create(priv, 'Jahresplanung', 'Geheime Rechnungen.'));
  d := document_create(home, 'Jahresbericht', 'Alte Rechnungen.');
  perform pg_temp.put('s_gone', d);
  perform object_delete(d);

  -- The text columns hold both analyses, and the old indexes are replaced.
  assert (select fts @@ to_tsquery('german', 'rechnung') and fts @@ to_tsquery('english', 'invoic')
          from document where object_id = pg_temp.g('s_open')), 'both languages are in fts';
  assert (select count(*) from pg_indexes
          where schemaname = current_schema() and indexname in ('document_fts', 'ticket_fts', 'message_fts')
            and indexdef like '%(fts)%') = 3, 'the three text indexes are on fts';
  assert exists (select 1 from pg_indexes where schemaname = current_schema() and indexname = 'object_title_trgm'),
    'no trigram index on titles';
  -- Every message partition has the column (it is defined on the parent).
  assert not exists (
    select 1 from pg_inherits i
    where i.inhparent = 'message'::regclass
      and not exists (select 1 from pg_attribute a
                      where a.attrelid = i.inhrelid and a.attname = 'fts' and not a.attisdropped)),
    'a message partition without fts';
  assert search_query('Häuser') @@ to_tsvector('german', 'Das Haus'), 'umlaut form and base word';
end $$;

-- The master finds the open and the private document; never the deleted one.
do $$
declare
  kinds text[] := array['document'];
begin
  assert (select array_agg(id order by id) from search_text('Rechnung', kinds, 50))
         = (select array_agg(x order by x) from unnest(array[pg_temp.g('s_open'), pg_temp.g('s_priv')]) x),
    'text: plural by singular, without the deleted document';
  assert (select count(*) from search_text('invoice', kinds, 50)) = 1, 'English plural by singular';
  assert (select count(*) from search_text('Rechnung', array['ticket'], 50)) = 0, 'the kinds asked for only';
  assert (select array_agg(id order by id) from search_titles('Jahres', kinds, 50))
         = (select array_agg(x order by x) from unnest(array[pg_temp.g('s_open'), pg_temp.g('s_priv')]) x),
    'titles: a part of the title, without the deleted document';
  assert (select id from search_titles('Jahresabschluss', kinds, 1)) = pg_temp.g('s_open'), 'the title itself first';
  assert (select score from search_titles('Jahresabschluss', kinds, 1)) >= 4, 'an exact title scores 4 or more';
  assert exists (select 1 from search_titles('Jahresabschluz', kinds, 50) where id = pg_temp.g('s_open')),
    'one wrong letter';
  assert (select count(*) from search_titles('ah', kinds, 50)) = 0, 'two characters match the start only';
  assert (select count(*) from search_titles('Ja', kinds, 50)) = 2, 'two characters at the start';
  assert (select count(*) from search_titles('%', kinds, 50)) = 0, 'a percent sign is a character';
  assert (select count(*) from search_titles('', kinds, 50)) = 0, 'nothing for nothing';
  assert (select count(*) from search_text('', kinds, 50)) = 0, 'nothing for nothing';
  assert (select count(*) from search_text('a & | ! ( <-> ) :* "', kinds, 50)) = 0, 'query syntax is text';
end $$;

-- Bob reads Home, not the private space: the functions apply his rights themselves.
set local role app_user;
select set_config('app.principal', (select bob from ctx2)::text, true);
do $$
declare
  kinds text[] := array['document'];
begin
  assert (select array_agg(id) from search_text('Rechnung', kinds, 50)) = array[pg_temp.g('s_open')],
    'text search must not return what the caller cannot read';
  assert (select array_agg(id) from search_titles('Jahres', kinds, 50)) = array[pg_temp.g('s_open')],
    'title search must not return what the caller cannot read';
  assert (select count(*) from search_titles('Jahresplanung', kinds, 50)) = 0, 'not by the exact title either';
  assert (select count(*) from search_titles('Jahresplanumg', kinds, 50)) = 0, 'nor by a close one';
end $$;
select set_config('app.principal', '', true);
do $$
begin
  assert (select count(*) from search_titles('Jahres', array['document'], 50)) = 0, 'no principal, nothing found';
  assert (select count(*) from search_text('Rechnung', array['document'], 50)) = 0, 'no principal, nothing found';
end $$;

-- 50. Tags: a facet of its own and edges of kind 'tag'; names unique within a space; a
-- tag the caller cannot read is refused when added and kept when there already.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  home uuid := (select home from ctx);
  ts   uuid := space_create('Tag space', home);
  hs   uuid := space_create('Tag hidden', home);
begin
  perform acl_override(ts);
  perform acl_set_inherits(ts, false);
  perform acl_grant(ts, pg_temp.g('alice'), 15);
  perform acl_grant(ts, pg_temp.g('bob'), 7);
  perform acl_override(hs);
  perform acl_set_inherits(hs, false);
  perform acl_grant(hs, pg_temp.g('alice'), 7);
  perform pg_temp.put('t_space', ts);
  perform pg_temp.put('t_hidden', hs);
  perform pg_temp.put('t_doc', document_create(ts, 'Tagged', 'x'));
  perform pg_temp.put('t_doc2', document_create(ts, 'Tagged too', 'x'));
end $$;

set local role app_user;
select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$
declare
  t1 uuid := tag_create(pg_temp.g('t_space'), ' Urgent ', 'red');
  th uuid := tag_create(pg_temp.g('t_hidden'), 'Secret');
begin
  perform pg_temp.put('t_urgent', t1);
  perform pg_temp.put('t_secret', th);
  assert (select name = 'Urgent' and color = 'red' from tag where object_id = t1), 'the name is trimmed';
  assert (select title from object where id = t1) = 'Urgent', 'the name is the title';
  assert tag_create(pg_temp.g('t_space'), 'urgent') = t1, 'the same name in another case is the same tag';
  perform tags_set(pg_temp.g('t_doc'), array[th, t1, th]);
  assert (select array_agg(dst order by position) from edge
          where src = pg_temp.g('t_doc') and kind = 'tag') = array[th, t1], 'in the order given, once each';
  assert exists (select 1 from op where object_id = pg_temp.g('t_doc') and kind = 'set'
                   and column_id is null and new -> 'tags' = to_jsonb(array[th, t1])), 'one log entry';
  begin
    perform tags_set(t1, array[th]);
    assert false, 'a tag was tagged';
  exception when raise_exception then null;
  end;
  begin
    perform tag_create(pg_temp.g('t_doc'), 'x');
    assert false, 'a tag was created outside a space';
  exception when raise_exception then null;
  end;
  begin
    perform tag_create(pg_temp.g('t_space'), 'with # sign');
    assert false, 'a name with a number sign was accepted';
  exception when check_violation then null;
  end;
end $$;

select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  t2 uuid;
begin
  assert (select array_agg(object_id) from tag
          where object_id in (pg_temp.g('t_urgent'), pg_temp.g('t_secret'))) = array[pg_temp.g('t_urgent')],
    'a tag of a space the caller cannot read is hidden';
  begin
    perform tag_create(pg_temp.g('t_hidden'), 'Mine');
    assert false, 'a tag was created in a space the caller cannot write';
  exception when insufficient_privilege then null;
  end;
  begin
    perform tags_set(pg_temp.g('t_doc2'), array[pg_temp.g('t_secret')]);
    assert false, 'a hidden tag was added';
  exception when raise_exception then null;
  end;
  t2 := tag_create(pg_temp.g('t_space'), 'Later', 'blue');
  perform pg_temp.put('t_later', t2);
  -- Bob's list has only what he was shown; the hidden tag survives his edit.
  perform tags_set(pg_temp.g('t_doc'), array[t2]);
  begin
    update tag set name = 'URGENT' where object_id = t2;
    assert false, 'two tags of one name in a space';
  exception when unique_violation then null;
  end;
  begin
    update tag set space = pg_temp.g('t_hidden') where object_id = t2;
    assert false, 'the space of a tag was changed directly';
  exception when insufficient_privilege then null;
  end;
  update tag set name = 'Someday', color = 'teal' where object_id = t2;
  assert (select title from object where id = t2) = 'Someday', 'renaming is a direct update';
end $$;

reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  t3 uuid;
begin
  assert (select array_agg(dst order by position) from edge
          where src = pg_temp.g('t_doc') and kind = 'tag') = array[pg_temp.g('t_later'), pg_temp.g('t_secret')],
    'the tag the editor could not read was kept, the one they removed is gone';
  begin
    perform object_move(pg_temp.g('t_later'), pg_temp.g('t_hidden'));
    assert false, 'a tag was moved';
  exception when raise_exception then null;
  end;
  -- In the trash the name is free; the tag comes back only while it still is.
  perform object_delete(pg_temp.g('t_urgent'));
  assert not (select live from tag where object_id = pg_temp.g('t_urgent')), 'a deleted tag is not live';
  t3 := tag_create(pg_temp.g('t_space'), 'urgent');
  assert t3 <> pg_temp.g('t_urgent'), 'the name of a deleted tag is free';
  begin
    perform object_restore(pg_temp.g('t_urgent'));
    assert false, 'a tag came back beside another of its name';
  exception when raise_exception then null;
  end;
  perform object_delete(t3);
  perform object_restore(pg_temp.g('t_urgent'));
  assert (select live from tag where object_id = pg_temp.g('t_urgent')), 'a restored tag is live';
  begin
    insert into edge (src, dst, kind, src_column)
    values (pg_temp.g('t_doc'), pg_temp.g('t_urgent'), 'tag',
            (select id from column_def where facet_id = facet('document') limit 1));
    assert false, 'a tag edge with a source column';
  exception when check_violation then null;
  end;
end $$;

-- 51. Templates: object_copy copies a space with its tables, columns, options, rows,
-- relations and views, with every id in a view's configuration replaced; the copy is
-- independent; template_save and template_use; rights on both ends.
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  home uuid := (select home from ctx);
  cs   uuid := space_create('Copy source');
  ro   uuid := space_create('Copy read-only');
begin
  perform acl_override(cs);
  perform acl_set_inherits(cs, false);
  perform acl_grant(cs, pg_temp.g('alice'), 15);
  perform acl_grant(cs, pg_temp.g('bob'), 1);
  perform acl_override(ro);
  perform acl_set_inherits(ro, false);
  perform acl_grant(ro, pg_temp.g('alice'), 1);
  perform acl_grant(ro, pg_temp.g('bob'), 7);
  perform pg_temp.put('c_src', cs);
  perform pg_temp.put('c_ro', ro);
  assert exists (select 1 from core_ref where name = 'templates'), 'the templates space';
end $$;

set local role app_user;
select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$
declare
  cs   uuid := pg_temp.g('c_src');
  co   uuid := datatable_create(cs, 'Companies');
  ct   uuid := datatable_create(cs, 'Contacts');
  f_ct int  := (select row_facet from datatable where object_id = ct);
  c_name int; c_comp int; c_stage int; ch_new int; ch_won int;
  r_co uuid; r_ct uuid; d uuid; hid uuid; v uuid; cp uuid; n_ct uuid; n_co uuid; nf int;
  cfg  jsonb; n_comp int; n_stage int; n_won int; n_row uuid; n_corow uuid; tpl uuid; used uuid;
begin
  perform datatable_add_column(co, 'Name', 'text');
  c_name  := datatable_add_column(ct, 'Name', 'text');
  c_comp  := datatable_add_column(ct, 'Company', 'relation', co);
  c_stage := facet_add_column(f_ct, 'Stage', 'choice');
  ch_new  := choice_add(c_stage, 'New', 'blue');
  ch_won  := choice_add(c_stage, 'Won', 'green');
  r_co := row_create(co, '{"Name": "Acme"}');
  r_ct := row_create(ct, jsonb_build_object('Name', 'Ada', 'Company', r_co, 'Stage', ch_won));
  d    := document_create(cs, 'Wiki', 'Start here.');
  perform document_create(d, 'Sub page', 'Below.');
  hid  := document_create(cs, 'Private', 'Not for the copy of others.');
  perform acl_override(hid);
  perform acl_set_inherits(hid, false);
  perform channel_create(cs, 'general');
  perform ticket_create(cs, 'A ticket');
  v := view_create(ct, 'By stage', ct, f_ct, 'board', jsonb_build_object(
    'group_by', c_stage, 'columns', jsonb_build_array(c_name, c_comp), 'date', 'created_at',
    'sorts', jsonb_build_array(jsonb_build_object('column', c_name, 'dir', 'asc')),
    'filters', jsonb_build_array(
      jsonb_build_object('column', c_stage, 'op', 'is', 'value', ch_won),
      jsonb_build_object('column', c_comp, 'op', 'has_any', 'value', jsonb_build_array(r_co)),
      jsonb_build_object('column', 'tags', 'op', 'has_any', 'value', jsonb_build_array(r_co))),
    'chart', jsonb_build_object('type', 'bar', 'x', c_stage, 'series', null,
                                'y', jsonb_build_object('agg', 'count', 'column', null))));
  perform pg_temp.put('c_table', ct);
  perform pg_temp.put('c_doc', d);

  -- Not into a container the caller only reads.
  begin
    perform object_copy(cs, pg_temp.g('c_ro'), true);
    assert false, 'copied into a read-only container';
  exception when insufficient_privilege then null;
  end;
  begin
    perform object_copy(r_ct, cs, true);
    assert false, 'a row was copied';
  exception when raise_exception then null;
  end;

  cp := object_copy(cs, (select home from ctx), true, 'The copy');
  perform pg_temp.put('c_copy', cp);
  assert (select title from object where id = cp) = 'The copy', 'the given title';
  assert (select array_agg(f.name || ':' || o.title order by f.name, o.title)
          from object o join facet_def f on f.id = o.facet_id where o.container_id = cp)
         = array['channel:general', 'datatable:Companies', 'datatable:Contacts',
                 'document:Private', 'document:Wiki'], 'tables, documents, channel; no ticket';
  assert exists (select 1 from object o join object p on p.id = o.container_id
                 where p.container_id = cp and o.title = 'Sub page'), 'pages below a page';
  select o.id, dt.row_facet into n_ct, nf
  from object o join datatable dt on dt.object_id = o.id
  where o.container_id = cp and o.title = 'Contacts';
  select o.id into n_co from object o where o.container_id = cp and o.title = 'Companies';
  assert nf <> f_ct, 'a row facet of its own';
  select id into n_comp from column_def where facet_id = nf and name = 'Company';
  select id into n_stage from column_def where facet_id = nf and name = 'Stage';
  assert (select target_facet from column_def where id = n_comp)
         = (select row_facet from datatable where object_id = n_co), 'the relation leads to the copied table';
  assert (select role from column_def where facet_id = nf and name = 'Name') = 'title', 'the title column';
  assert (select array_agg(label || ':' || color order by position) from column_choice
          where column_id = n_stage) = array['New:blue', 'Won:green'], 'the options';
  select id into n_won from column_choice where column_id = n_stage and label = 'Won';
  select id into n_row from object where container_id = n_ct and title = 'Ada';
  select id into n_corow from object where container_id = n_co and title = 'Acme';
  assert n_row is not null and n_corow is not null and n_row <> r_ct, 'the rows';
  execute format('select %I from %I where object_id = $1', 'c_' || n_stage,
                 (select pg_table from facet_def where id = nf)) into n_stage using n_row;
  assert n_stage = n_won, 'the option of the copied row is the copied option';
  select id into n_stage from column_def where facet_id = nf and name = 'Stage';
  assert (select array_agg(dst) from edge where src = n_row and kind = 'relation'
            and src_column = n_comp) = array[n_corow], 'the relation points to the copied row';
  select sv.config into strict cfg
  from saved_view sv join object o on o.id = sv.object_id
  where o.container_id = n_ct and sv.source = n_ct and sv.source_facet = nf;
  assert cfg = jsonb_build_object(
    'group_by', n_stage,
    'columns', jsonb_build_array((select id from column_def where facet_id = nf and name = 'Name'), n_comp),
    'date', 'created_at',
    'sorts', jsonb_build_array(jsonb_build_object(
      'column', (select id from column_def where facet_id = nf and name = 'Name'), 'dir', 'asc')),
    'filters', jsonb_build_array(
      jsonb_build_object('column', n_stage, 'op', 'is', 'value', n_won),
      jsonb_build_object('column', n_comp, 'op', 'has_any', 'value', jsonb_build_array(n_corow)),
      jsonb_build_object('column', 'tags', 'op', 'has_any', 'value', jsonb_build_array(n_corow))),
    'chart', jsonb_build_object('type', 'bar', 'x', n_stage, 'series', null,
                                'y', jsonb_build_object('agg', 'count', 'column', null))),
    'the configuration of the copied view: ' || cfg;
  -- The copy inherits from its new container and starts in the initial state.
  assert not exists (select 1 from object o
                     where o.id in (with recursive sub as (
                                      select cp as id
                                      union all
                                      select c.id from object c join sub on c.container_id = sub.id)
                                    select id from sub)
                       and o.acl_id <> (select acl_id from object where id = cp)),
         'no permissions are copied';

  -- Independent: a change to the source does not reach the copy.
  update document set title = 'Wiki changed' where object_id = d;
  perform choice_add(c_stage, 'Lost', 'red');
  assert not exists (select 1 from object o where o.container_id = cp and o.title = 'Wiki changed');
  assert (select count(*) from column_choice where column_id = n_stage) = 2;

  -- A template: a copy without rows inside the template object.
  tpl := template_save(ct, 'Contact list', 'People and their stage');
  perform pg_temp.put('c_tpl', tpl);
  assert (select kind = 'datatable' and source is not null from template where object_id = tpl);
  assert (select o.container_id from template t join object o on o.id = t.source
          where t.object_id = tpl) = tpl, 'the blueprint lies inside the template';
  assert not exists (select 1 from template t join object o on o.container_id = t.source
                     join facet_def f on f.id = o.facet_id
                     where t.object_id = tpl and not f.is_system), 'no rows in the blueprint';
  assert can(tpl, 4), 'the creator writes their template';
  used := template_use(tpl, cs, 'Leads');
  assert (select title from object where id = used) = 'Leads';
  assert (select count(*) from column_def cd join datatable dt on dt.row_facet = cd.facet_id
          where dt.object_id = used) = 3, 'the columns of the template';
  -- The relation of a table copied alone still leads to the original target table.
  assert (select cd.target_facet from column_def cd join datatable dt on dt.row_facet = cd.facet_id
          where dt.object_id = used and cd.name = 'Company')
         = (select row_facet from datatable where object_id = co);
  begin
    perform template_create('document', 'Fake built-in', '', 'project');
    assert false, 'an ordinary user made a built-in template';
  exception when insufficient_privilege then null;
  end;
end $$;

select set_config('app.principal', pg_temp.g('bob')::text, true);
do $$
declare
  tpl  uuid := pg_temp.g('c_tpl');
  cp   uuid;
  used uuid;
begin
  -- Everyone reads a template and uses it where they may write; nobody else changes it.
  assert exists (select 1 from template where object_id = tpl), 'templates are readable';
  assert not can(tpl, 4);
  update template set name = 'Mine now' where object_id = tpl;
  assert (select name from template where object_id = tpl) = 'Contact list', 'not renamed by another';
  begin
    perform object_delete(tpl);
    assert false, 'another user deleted the template';
  exception when insufficient_privilege then null;
  end;
  used := template_use(tpl, pg_temp.g('c_ro'));
  assert (select title from object where id = used) = 'Contacts';
  begin
    perform template_use(tpl, pg_temp.g('c_src'));
    assert false, 'used into a container without write';
  exception when insufficient_privilege then null;
  end;
  begin
    perform template_save(pg_temp.g('c_doc'), 'x');
    assert false, 'saved as template with read only';
  exception when insufficient_privilege then null;
  end;
  -- A reader copies what they can read: the private page is left out.
  cp := object_copy(pg_temp.g('c_src'), pg_temp.g('c_ro'), true);
  assert (select count(*) from object where container_id = cp and title = 'Wiki changed') = 1;
  assert not exists (select 1 from object where container_id = cp and title = 'Private'),
         'what the caller cannot read is not copied';
end $$;

select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$
begin
  update template set name = 'Contacts list' where object_id = pg_temp.g('c_tpl');
  assert (select title from object where id = pg_temp.g('c_tpl')) = 'Contacts list', 'renamed by its creator';
  begin
    update template set kind = 'space' where object_id = pg_temp.g('c_tpl');
    assert false, 'the kind of a template was changed';
  exception when insufficient_privilege then null;
  end;
  perform object_delete(pg_temp.g('c_tpl'));
  begin
    perform template_use(pg_temp.g('c_tpl'), pg_temp.g('c_src'));
    assert false, 'a deleted template was used';
  exception when insufficient_privilege then null;
  end;
end $$;

reset role;

-- ---------------------------------------------------------------------------
-- 07_security.sql: the fixes of the security review
-- ---------------------------------------------------------------------------
-- olga administers a root space, walter writes in it, rita reads it. walter also writes
-- in a second root space.
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  olga   uuid := principal_create('user', 'sec_olga');
  walter uuid := principal_create('user', 'sec_walter');
  rita   uuid := principal_create('user', 'sec_rita');
  team   uuid := space_create('Sec team');
  other  uuid := space_create('Sec other');
begin
  perform acl_grant(team, olga, 15);
  perform acl_grant(team, walter, 7);
  perform acl_grant(team, rita, 1);
  perform acl_grant(other, walter, 7);
  perform pg_temp.put('x_olga', olga);
  perform pg_temp.put('x_walter', walter);
  perform pg_temp.put('x_rita', rita);
  perform pg_temp.put('x_team', team);
  perform pg_temp.put('x_other', other);
  perform pg_temp.put('x_page', document_create(team, 'A page of the team'));
  perform pg_temp.put('x_sub', space_create('Sec sub', team));
end $$;

set local role app_user;

-- 60. (D3) A space that its creator restricts to themselves stays with the administrators
-- of the space around it; everyone else loses it.
select set_config('app.principal', pg_temp.g('x_walter')::text, true);
do $$
declare
  nest uuid := space_create('Sec nest', pg_temp.g('x_team'));
begin
  perform acl_override(nest);
  perform acl_set_inherits(nest, false);
  perform pg_temp.put('x_nest', nest);
  perform pg_temp.put('x_mine', document_create(nest, 'Sec mine'));
  perform container_workflow_set(nest, facet('document'),
            (select id from workflow where name = 'ticket'));
end $$;
select set_config('app.principal', pg_temp.g('x_rita')::text, true);
do $$ begin
  assert my_rights(pg_temp.g('x_nest')) = 0, 'a reader of the space must lose the restricted part';
  assert not exists (select 1 from document where title = 'Sec mine'), 'the restricted page leaked';
end $$;
select set_config('app.principal', pg_temp.g('x_olga')::text, true);
do $$ begin
  assert my_rights(pg_temp.g('x_nest')) = 15, 'the administrator of the space keeps the restricted part';
  assert exists (select 1 from document where title = 'Sec mine'), 'the administrator must see the page';
  perform acl_grant(pg_temp.g('x_nest'), pg_temp.g('x_walter'), 1);   -- and can take it back
end $$;
select set_config('app.principal', pg_temp.g('x_walter')::text, true);
do $$ begin
  assert my_rights(pg_temp.g('x_nest')) = 1, 'the administrator lowered the creator''s rights';
end $$;
reset role;
select set_config('app.principal', system_principal()::text, true);
select acl_grant(pg_temp.g('x_nest'), pg_temp.g('x_walter'), 15);
set local role app_user;

-- 61. (F2) A move that changes the permissions of the object needs the admin right on it.
select set_config('app.principal', pg_temp.g('x_walter')::text, true);
do $$
declare
  own uuid;
begin
  begin
    perform object_move(pg_temp.g('x_page'), pg_temp.g('x_nest'));
    assert false, 'a writer took a page away by moving it into their restricted space';
  exception when insufficient_privilege then null;
  end;
  begin
    perform object_move(pg_temp.g('x_page'), pg_temp.g('x_other'));
    assert false, 'a writer moved a page of others under other permissions';
  exception when insufficient_privilege then null;
  end;
  -- Within the same permissions write is enough, there and back.
  perform object_move(pg_temp.g('x_page'), pg_temp.g('x_sub'));
  perform object_move(pg_temp.g('x_page'), pg_temp.g('x_team'));
  -- What they created they may take along (owner rule).
  own := document_create(pg_temp.g('x_team'), 'Sec own');
  perform object_move(own, pg_temp.g('x_other'));
  assert (select acl_id from object where id = own)
       = (select acl_id from object where id = pg_temp.g('x_other')), 'the moved page follows its new place';
end $$;
select set_config('app.principal', pg_temp.g('x_olga')::text, true);
select object_move(pg_temp.g('x_page'), pg_temp.g('x_nest'));   -- the administrator may
select object_move(pg_temp.g('x_page'), pg_temp.g('x_team'));

-- 62. (F13) The built-in spaces cannot be deleted, by a user or by the master.
select set_config('app.principal', pg_temp.g('alice')::text, true);
do $$ begin
  begin
    perform object_delete(pg_temp.g('home'));
    assert false, 'Home was deleted by a user';
  exception when raise_exception then null;
  end;
end $$;
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  r record;
begin
  for r in select name, object_id from core_ref loop
    begin
      perform object_delete(r.object_id);
      assert false, 'the master deleted the built-in space ' || r.name;
    exception when raise_exception then null;
    end;
  end loop;
end $$;
set local role app_user;

-- 63. (F6) The log entries of permission changes are read with the admin right.
select set_config('app.principal', pg_temp.g('x_rita')::text, true);
do $$ begin
  assert exists (select 1 from op where object_id = pg_temp.g('x_page')), 'a reader reads the log of a page';
  assert not exists (select 1 from op where kind = 'acl'), 'a reader read the history of rights';
end $$;
select set_config('app.principal', pg_temp.g('x_olga')::text, true);
do $$ begin
  assert (select count(*) from op where object_id = pg_temp.g('x_team') and kind = 'acl') = 3,
    'the administrator reads the history of rights';
end $$;

-- 64. (F18) Rights first: unknown, unreadable and unsuitable objects are refused alike.
select set_config('app.principal', pg_temp.g('x_rita')::text, true);
do $$
declare
  v_id uuid;
  v_n  int := 0;
begin
  foreach v_id in array array[uuidv7(), pg_temp.g('x_mine'), pg_temp.g('x_nest')] loop
    begin perform acl_override(v_id);                    assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform object_move(v_id, pg_temp.g('x_team')); assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform object_delete(v_id);                   assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform object_set_state(v_id, 'no state');    assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform channel_create(v_id, 'c');             assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform ticket_create(v_id, 't');              assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform tag_create(v_id, 'tag');               assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
    begin perform row_create(v_id, '{"No": 1}');         assert false; exception when insufficient_privilege then v_n := v_n + 1; end;
  end loop;
  assert v_n = 24, 'every call must be refused as not permitted';
  begin
    perform partitions_ensure(1);
    assert false, 'a user made partitions';
  exception when insufficient_privilege then null;
  end;
end $$;
select set_config('app.principal', '', true);
do $$ begin
  begin
    perform acl_override(pg_temp.g('x_nest'));
    assert false, 'acl_override answered without a principal';
  exception when insufficient_privilege then null;
  end;
end $$;
reset role;
select set_config('app.principal', system_principal()::text, true);
do $$ begin
  begin
    perform partitions_ensure(25);
    assert false, 'partitions for more than two years';
  exception when raise_exception then null;
  end;
end $$;
set local role app_user;

-- 65. (F19) Rich text changes only through richtext_save: documents and user tables.
select set_config('app.principal', pg_temp.g('x_walter')::text, true);
do $$
declare
  t   uuid := datatable_create(pg_temp.g('x_nest'), 'Sec notes');
  f   int  := (select row_facet from datatable where object_id = t);
  tn  text := (select pg_table from facet_def where id = f);
  c_t int  := datatable_add_column(t, 'Name', 'text');
  c_r int  := datatable_add_column(t, 'Notes', 'richtext');
  r   uuid := row_create(t, '{"Name": "one"}');
begin
  perform pg_temp.put('x_table', t);
  begin
    update document set body = 'direct' where object_id = pg_temp.g('x_mine');
    assert false, 'the body of a document was written directly';
  exception when raise_exception then null;
  end;
  update document set title = 'Sec mine' where object_id = pg_temp.g('x_mine');   -- other columns are free
  begin
    execute format('update %I set %I = $1 where object_id = $2', tn, 'c_' || c_r) using 'direct', r;
    assert false, 'the rich text of a row was written directly';
  exception when raise_exception then null;
  end;
  execute format('update %I set %I = $1 where object_id = $2', tn, 'c_' || c_t) using 'two', r;
  perform richtext_save(r, c_r, '\x00'::bytea, 'through the function');
  -- A view of this table, kept in the team space (check 66).
  perform pg_temp.put('x_view', view_create(pg_temp.g('x_team'), 'Sec view', t, f, 'grid', '{}'));
end $$;

-- 66. (D2) No answer about what the caller cannot read.
do $$ begin
  assert workflow_in(facet('document'), pg_temp.g('x_nest')) = (select id from workflow where name = 'ticket'),
    'who reads the space gets its workflow';
  assert (select count(*) from container_workflow where container_id = pg_temp.g('x_nest')) = 1;
  assert (select count(*) from saved_view where object_id = pg_temp.g('x_view')) = 1;
  insert into read_marker (principal_id, container_id, last_read_at)
    values (pg_temp.g('x_walter'), pg_temp.g('x_nest'), now());
end $$;
select set_config('app.principal', pg_temp.g('x_rita')::text, true);
do $$ begin
  begin
    perform object_within(pg_temp.g('x_mine'), pg_temp.g('x_nest'));
    assert false, 'object_within is callable by the application role';
  exception when insufficient_privilege then null;
  end;
  begin
    perform workflow_for(facet('document'), pg_temp.g('x_nest'));
    assert false, 'workflow_for is callable by the application role';
  exception when insufficient_privilege then null;
  end;
  assert workflow_in(facet('document'), pg_temp.g('x_nest'))
       = (select workflow_id from facet_def where name = 'document'), 'an unreadable space answers like none';
  assert workflow_in(facet('document'), uuidv7())
       = (select workflow_id from facet_def where name = 'document');
  assert not in_templates(pg_temp.g('x_mine')) and not in_templates(uuidv7());
  assert (select count(*) from container_workflow where container_id = pg_temp.g('x_nest')) = 0,
    'the overrides of an unreadable space leaked';
  assert exists (select 1 from object where id = pg_temp.g('x_view')), 'the view object is in a readable space';
  assert (select count(*) from saved_view where object_id = pg_temp.g('x_view')) = 0,
    'a view named a source its reader cannot read';
  begin
    insert into read_marker (principal_id, container_id, last_read_at)
      values (pg_temp.g('x_rita'), pg_temp.g('x_nest'), now());
    assert false, 'a read marker on an unreadable object was accepted';
  exception when insufficient_privilege then null;
  end;
  begin
    insert into read_marker (principal_id, container_id, last_read_at)
      values (pg_temp.g('x_rita'), uuidv7(), now());
    assert false, 'a read marker on nothing was accepted';
  exception when insufficient_privilege then null;
  end;
end $$;

reset role;

-- 67. (F3) The body of a message names people; a linked object is only said to be one.
select set_config('app.principal', system_principal()::text, true);
do $$
declare
  v_content jsonb := jsonb_build_object('type', 'doc', 'content', jsonb_build_array(
    jsonb_build_object('type', 'paragraph', 'content', jsonb_build_array(
      jsonb_build_object('type', 'text', 'text', 'see '),
      jsonb_build_object('type', 'mention', 'attrs', jsonb_build_object('id', pg_temp.g('x_mine'))),
      jsonb_build_object('type', 'hardBreak'),
      jsonb_build_object('type', 'mention', 'attrs', jsonb_build_object('id', pg_temp.g('x_rita'))),
      jsonb_build_object('type', 'mention', 'attrs', jsonb_build_object('id', uuidv7())))),
    jsonb_build_object('type', 'bulletList', 'content', jsonb_build_array(
      jsonb_build_object('type', 'listItem', 'content', jsonb_build_array(
        jsonb_build_object('type', 'paragraph', 'content', jsonb_build_array(
          jsonb_build_object('type', 'text', 'text', 'first'))),
        jsonb_build_object('type', 'paragraph', 'content', jsonb_build_array(
          jsonb_build_object('type', 'text', 'text', 'second'))))))),
    jsonb_build_object('type', 'blockquote', 'content', jsonb_build_array(
      jsonb_build_object('type', 'paragraph', 'content', jsonb_build_array(
        jsonb_build_object('type', 'mention', 'attrs', jsonb_build_object('id', pg_temp.g('x_table'))))))),
    jsonb_build_object('type', 'codeBlock', 'content', jsonb_build_array(
      jsonb_build_object('type', 'text', 'text', E'a\nb'))),
    jsonb_build_object('type', 'codeBlock'),
    jsonb_build_object('type', 'paragraph')));
  v_body text := message_body(v_content);
begin
  assert v_body = E'see [document] @sec_rita@someone\n- first\nsecond\n[table]\na\nb', 'the body: ' || v_body;
  assert position('Sec mine' in v_body) = 0, 'a title in a body';
end $$;

-- ---- Catalog probes of docs/security-review.md, section 1 ---------------------------------
-- Run as the owner. They hold for everything this file created above as well (tables of
-- users, their views), which is the point: a new table or function must not open a door.
do $$
declare
  v text;
begin
  -- Probe 1: no security definer function without a pinned search_path.
  select string_agg(p.proname, ', ') into v
  from pg_proc p
  where p.pronamespace = current_schema()::regnamespace and p.prosecdef
    and not exists (select 1 from unnest(coalesce(p.proconfig, '{}')) c where c like 'search_path=%');
  assert v is null, 'security definer without search_path: ' || v;

  -- Probe 2: readable without row level security are only the catalog, the workflows,
  -- core_ref, membership, session and the migration list.
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p')
    and not c.relispartition and not c.relrowsecurity
    and has_any_column_privilege('app_user', c.oid, 'select')
    and c.relname not in ('facet_def', 'column_def', 'column_choice', 'workflow', 'workflow_state',
                          'workflow_transition', 'container_workflow', 'core_ref', 'membership',
                          'session', 'schema_migration');
  assert v is null, 'readable without row level security: ' || v;

  -- Probe 3: direct writes, column grants included (the checklist's query misses those).
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p')
    and not c.relispartition
    and (has_any_column_privilege('app_user', c.oid, 'insert')
         or has_any_column_privilege('app_user', c.oid, 'update')
         or has_table_privilege('app_user', c.oid, 'delete'))
    and c.relname !~ '^row_[0-9]+$'
    and c.relname not in ('space', 'document', 'channel', 'ticket', 'read_marker', 'session',
                          'notification', 'tag', 'template');
  assert v is null, 'writable by the application role: ' || v;
  -- ... and each of them except session is guarded by row level security.
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p')
    and not c.relispartition and not c.relrowsecurity and c.relname <> 'session'
    and (has_any_column_privilege('app_user', c.oid, 'insert')
         or has_any_column_privilege('app_user', c.oid, 'update')
         or has_table_privilege('app_user', c.oid, 'delete'));
  assert v is null, 'writable without row level security: ' || v;

  -- Probe 4: every view runs with the caller's rights.
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relkind = 'v'
    and not coalesce('security_invoker=true' = any (c.reloptions), false);
  assert v is null, 'view without security_invoker: ' || v;

  -- Probe 5: no partition is reachable directly.
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relispartition
    and has_any_column_privilege('app_user', c.oid, 'select');
  assert v is null, 'partition readable directly: ' || v;

  -- Probe 6: row level security without a read policy.
  select string_agg(c.relname, ', ') into v
  from pg_class c
  where c.relnamespace = current_schema()::regnamespace and c.relkind in ('r', 'p') and c.relrowsecurity
    and has_any_column_privilege('app_user', c.oid, 'select')
    and not exists (select 1 from pg_policy p where p.polrelid = c.oid and p.polcmd in ('r', '*'));
  assert v is null, 'row level security without a read policy: ' || v;

  -- Probe 8: the internal helpers stay closed to the application role.
  select string_agg(n, ', ') into v
  from unnest(array['acl_recompute', 'acl_rematerialize', 'facet_secure', 'facet_view_refresh',
                    'mention_people', 'notification_add', 'object_create', 'object_guard_structural',
                    'principal_has_right', 'refs_replace', 'object_within', 'workflow_for',
                    'container_write_guard', 'message_body', 'message_body_lines',
                    'message_mention_text']) n
  where exists (select 1 from pg_proc p
                where p.pronamespace = current_schema()::regnamespace and p.proname = n
                  and has_function_privilege('app_user', p.oid, 'execute'));
  assert v is null, 'internal function callable by the application role: ' || v;

  -- Probe 9: no schema changes, no credentials, no ACL entries.
  assert not has_schema_privilege('app_user', current_schema(), 'create'), 'app_user may create in the schema';
  assert not has_any_column_privilege('app_user', 'credential', 'select'), 'app_user reads credentials';
  assert not has_any_column_privilege('app_user', 'acl_entry', 'select'), 'app_user reads acl entries';
end $$;

select 'all checks passed' as result;
rollback;
