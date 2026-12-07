-- 03_milestone1.sql
-- Migration 2: what milestone 1 needs on top of the core.
--   * username/password login, with the system principal as the single master account
--   * change notifications for live updates
--   * column rename and drop
--   * one write path for rich text (CRDT state and plain-text projection together)
-- Run as the schema owner after 01_core.sql and 02_seed.sql.

begin;

-- ---------------------------------------------------------------------------
-- The master is the system principal. The seeded admin user is removed.
-- ---------------------------------------------------------------------------

do $$
declare
  a uuid := (select object_id from principal where name = 'admin');
begin
  if a is not null then
    delete from acl_entry  where principal_id = a;      -- recomputes acl_effective
    delete from membership where member_id = a or group_id = a;
    delete from principal  where object_id = a;
    delete from object     where id = a;
  end if;
end $$;

-- ---------------------------------------------------------------------------
-- Login
-- The application hashes and verifies passwords (Argon2id). The database only stores
-- the PHC string. The table has no grants; it is reachable through the two functions.
-- ---------------------------------------------------------------------------

create table credential (
  principal_id  uuid primary key references principal,
  password_hash text not null,
  updated_at    timestamptz not null default now()
);

-- Called before any principal is set. Returns no row for unknown names, groups,
-- deleted principals and principals without a password.
create function auth_lookup(p_name text)
returns table (principal_id uuid, password_hash text)
language sql stable security definer set search_path from current as $$
  select c.principal_id, c.password_hash
  from principal p
  join credential c on c.principal_id = p.object_id
  join object o on o.id = p.object_id
  where p.name = p_name and p.kind <> 'group' and o.deleted_at is null
$$;

-- The master may set any password; everyone else only their own.
create function auth_set_password(p_principal uuid, p_hash text) returns void
language plpgsql security definer set search_path from current as $$
begin
  if app_principal() is null
     or (app_principal() <> system_principal() and app_principal() <> p_principal) then
    perform deny();
  end if;
  if p_hash !~ '^\$argon2id\$' then
    raise exception 'password_hash must be an Argon2id PHC string';
  end if;
  if not exists (select 1 from principal where object_id = p_principal and kind <> 'group') then
    raise exception 'no such user';
  end if;
  insert into credential (principal_id, password_hash) values (p_principal, p_hash)
  on conflict (principal_id) do update
    set password_hash = excluded.password_hash, updated_at = now();
end $$;

revoke execute on function auth_lookup(text) from public;
grant  execute on function auth_lookup(text) to app_user;

-- ---------------------------------------------------------------------------
-- Live updates
-- One notification per changed object and transaction (identical payloads are collapsed).
-- Payload: "<object_id> <container_id>". Listeners get ids only and refetch through RLS.
-- ---------------------------------------------------------------------------

create function op_notify() returns trigger
language plpgsql security definer set search_path from current as $$
begin
  perform pg_notify('op',
    new.object_id::text || ' ' ||
    coalesce((select container_id::text from object where id = new.object_id), ''));
  return null;
end $$;

create trigger op_notify after insert on op
  for each row execute function op_notify();

-- ---------------------------------------------------------------------------
-- Column rename and drop
-- ---------------------------------------------------------------------------

-- Renames and drops change the view's column list, which "create or replace" cannot do.
create or replace function facet_view_refresh(p_facet int) returns void
language plpgsql security definer set search_path from current as $$
declare
  t    text;
  cols text;
begin
  select pg_table into strict t from facet_def where id = p_facet;
  select string_agg(format('%I as %I', pg_name, name), ', ' order by id) into cols
  from column_def where facet_id = p_facet and dropped_at is null;
  execute format('drop view if exists %I', 'v_' || t);
  execute format(
    'create view %I with (security_invoker = true) as select object_id%s from %I',
    'v_' || t, coalesce(', ' || cols, ''), t);
  execute format('grant select on %I to app_user', 'v_' || t);
end $$;

-- Returns the column if the caller may change the schema of its facet.
create function column_for_change(p_column int) returns column_def
language plpgsql stable security definer set search_path from current as $$
declare
  c column_def;
  f facet_def;
begin
  select * into c from column_def where id = p_column and dropped_at is null;
  if not found then
    raise exception 'no such column';
  end if;
  if c.is_system then
    raise exception 'system columns are protected';
  end if;
  select * into strict f from facet_def where id = c.facet_id;
  if f.is_system then
    if app_principal() is distinct from system_principal() then
      perform deny();
    end if;
  elsif not may_admin(f.owner_object) then
    perform deny();
  end if;
  return c;
end $$;

-- Changes the display name only. The physical column and the log are untouched.
create function facet_rename_column(p_column int, p_name text) returns void
language plpgsql security definer set search_path from current as $$
declare
  c column_def := column_for_change(p_column);
begin
  update column_def set name = p_name where id = c.id;
  if not (select is_system from facet_def where id = c.facet_id) then
    perform facet_view_refresh(c.facet_id);
  end if;
end $$;

-- Soft drop: the physical column and its history stay, the column leaves the catalog.
create function facet_drop_column(p_column int) returns void
language plpgsql security definer set search_path from current as $$
declare
  c column_def := column_for_change(p_column);
begin
  update column_def set dropped_at = now() where id = c.id;
  delete from edge where src_column = c.id;
  if not (select is_system from facet_def where id = c.facet_id) then
    perform facet_view_refresh(c.facet_id);
  end if;
end $$;

create function datatable_rename(p_table uuid, p_name text) returns void
language plpgsql security definer set search_path from current as $$
begin
  if not may_admin(p_table) then
    perform deny();
  end if;
  update datatable set name = p_name where object_id = p_table;
end $$;

-- ---------------------------------------------------------------------------
-- Rich text: one write path
-- The collaboration server calls this on its debounced save, as the last editor.
-- State and projection are written together, so they cannot drift apart.
-- ---------------------------------------------------------------------------

create function richtext_save(p_obj uuid, p_column int, p_state bytea, p_text text) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl   bigint;
  v_facet int;
  v_t     text;
  v_pg    text;
begin
  select acl_id, facet_id into v_acl, v_facet from object where id = p_obj and deleted_at is null;
  if not found or not has_right(v_acl, 4) then
    perform deny();
  end if;
  select c.pg_name, f.pg_table into v_pg, v_t
  from column_def c join facet_def f on f.id = c.facet_id
  where c.id = p_column and c.facet_id = v_facet and c.kind = 'richtext' and c.dropped_at is null;
  if not found then
    raise exception 'not a rich-text column of this object';
  end if;

  insert into richtext_state (object_id, column_id, state) values (p_obj, p_column, p_state)
  on conflict (object_id, column_id) do update set state = excluded.state, updated_at = now();
  execute format('update %I set %I = $1 where object_id = $2', v_t, v_pg) using p_text, p_obj;
end $$;

-- Direct writes to the state would bypass the projection.
drop policy richtext_state_write on richtext_state;
revoke insert, update on richtext_state from app_user;

commit;
