-- 99_smoke.sql
-- Checks the core invariants against the seeded data. Rolls everything back.
-- Run with psql as the schema owner after 01_core.sql, 02_seed.sql, 03_milestone1.sql and 04_app.sql.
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
begin
  bob  := principal_create('user', 'bob');
  priv := space_create('Private', (select home from ctx));
  perform acl_override(priv);
  perform acl_set_inherits(priv, false);   -- keeps the caller (system) as admin
  perform document_create(priv, 'Secret plan', 'Not for everyone.');
  create temp table ctx2 as select priv, bob;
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
  assert scope_incomplete((select home from ctx)), 'marker must be on for Home';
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
  update document set body = body || ' Edited.' where object_id = (select doc from ctx);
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

reset role;
select 'all checks passed' as result;
rollback;
