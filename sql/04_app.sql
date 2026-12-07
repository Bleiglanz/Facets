-- 04_app.sql
-- Migration 3: what the web application needs on top of the data model.
--   * login sessions
--   * a navigation view and breadcrumb path over the system facets
--   * rights and sharing helpers for the UI
--   * group membership
--   * restore from trash
--   * change notifications for schema changes
--   * a full-text index for documents
-- Run as the schema owner after 03_milestone1.sql.

begin;

-- ---------------------------------------------------------------------------
-- Sessions. The cookie holds a random token; the table holds only its SHA-256.
-- ---------------------------------------------------------------------------

create table session (
  token_hash   bytea primary key,
  principal_id uuid not null references principal,
  created_at   timestamptz not null default now(),
  last_seen    timestamptz not null default now(),
  expires_at   timestamptz not null
);
create index session_principal on session (principal_id);
create index session_expires on session (expires_at);
grant select, insert, update, delete on session to app_user;

-- ---------------------------------------------------------------------------
-- Navigation: every object of a system facet with its title.
-- Rows of user tables are not navigation nodes and are left out.
-- Runs with the caller's rights, so RLS applies.
-- ---------------------------------------------------------------------------

create view node with (security_invoker = true) as
select o.id,
       o.container_id,
       f.name as facet,
       coalesce(s.name, d.title, t.name, p.name) as title,
       o.workflow_id,
       o.state_id,
       o.created_by,
       o.created_at,
       o.deleted_at
from object o
join facet_def f on f.id = o.facet_id and f.is_system
left join space     s on s.object_id = o.id
left join document  d on d.object_id = o.id
left join datatable t on t.object_id = o.id
left join principal p on p.object_id = o.id;
grant select on node to app_user;

-- Breadcrumb from the root down to p_obj. Stops at the first unreadable ancestor.
create function node_path(p_obj uuid)
returns table (id uuid, facet text, title text, depth int)
language sql stable set search_path from current as $$
  with recursive up as (
    select n.id, n.container_id, n.facet, n.title, 0 as depth from node n where n.id = p_obj
    union all
    select n.id, n.container_id, n.facet, n.title, up.depth + 1
    from node n join up on n.id = up.container_id
  )
  select up.id, up.facet, up.title, up.depth from up order by up.depth desc
$$;

-- ---------------------------------------------------------------------------
-- Rights and sharing helpers
-- ---------------------------------------------------------------------------

-- The caller's rights bitmask on an object, as the UI should treat it:
-- 15 for the master, the admin bit added for the creator (owner rule, see may_admin),
-- 0 for unknown and unreadable objects alike.
create function my_rights(p_obj uuid) returns int
language sql stable security definer set search_path from current as $$
  select coalesce((
    select case
             when is_master() then 15
             when o.created_by = app_principal() and r.rights & 4 <> 0 then r.rights | 8
             else r.rights
           end
    from object o
    cross join lateral (
      select coalesce(bit_or(e.rights), 0) as rights
      from acl_effective e
      where e.acl_id = o.acl_id and e.principal_id = any (app_principals())) r
    where o.id = p_obj), 0)
$$;

-- Where an object's permissions come from. Needs the read right.
create function acl_info(p_obj uuid)
returns table (is_override boolean, inherits boolean, source_object uuid)
language plpgsql stable security definer set search_path from current as $$
declare
  v_acl bigint;
begin
  select o.acl_id into v_acl from object o where o.id = p_obj;
  if not found or not has_right(v_acl, 1) then
    perform deny();
  end if;
  return query
    select a.owner_object = p_obj, a.inherits, a.owner_object
    from acl a where a.id = v_acl;
end $$;

-- Who has which rights on an object. Needs the admin right or ownership (may_admin).
-- direct = the entry is set on the acl itself, not inherited from above.
create function acl_list(p_obj uuid)
returns table (principal_id uuid, name text, kind text, rights int, direct boolean)
language plpgsql stable security definer set search_path from current as $$
declare
  v_acl bigint;
begin
  select o.acl_id into v_acl from object o where o.id = p_obj;
  if not found or not may_admin(p_obj) then
    perform deny();
  end if;
  return query
    select e.principal_id, p.name, p.kind, e.rights, en.principal_id is not null
    from acl_effective e
    join principal p on p.object_id = e.principal_id
    left join acl_entry en on en.acl_id = e.acl_id and en.principal_id = e.principal_id
    where e.acl_id = v_acl
    order by p.kind, p.name;
end $$;

-- ---------------------------------------------------------------------------
-- Groups. Flat: a group's members are users or services, never other groups.
-- Only the master manages membership. "everyone" is maintained automatically.
-- ---------------------------------------------------------------------------

create function group_set_member(p_group uuid, p_member uuid, p_is_member boolean) returns void
language plpgsql security definer set search_path from current as $$
begin
  if app_principal() is distinct from system_principal() then
    perform deny();
  end if;
  if p_group = everyone_principal() then
    raise exception 'membership of "everyone" is automatic';
  end if;
  if not exists (select 1 from principal where object_id = p_group and kind = 'group') then
    raise exception 'not a group';
  end if;
  if not exists (select 1 from principal where object_id = p_member and kind <> 'group') then
    raise exception 'members must be users or services';
  end if;
  if p_is_member then
    insert into membership (group_id, member_id) values (p_group, p_member)
    on conflict do nothing;
  else
    delete from membership where group_id = p_group and member_id = p_member;
  end if;
end $$;

-- ---------------------------------------------------------------------------
-- Restore from trash: clears exactly the deletion that removed p_obj.
-- ---------------------------------------------------------------------------

alter table op drop constraint op_kind_check;
alter table op add constraint op_kind_check check (kind in
  ('create', 'set', 'text_version', 'delete', 'restore', 'move', 'state', 'acl'));

create function object_restore(p_obj uuid) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl bigint;
  v_ts  timestamptz;
  v_container uuid;
begin
  select acl_id, deleted_at, container_id into v_acl, v_ts, v_container
  from object where id = p_obj;
  if not found or not has_right(v_acl, 4) then
    perform deny();
  end if;
  if v_ts is null then
    raise exception 'object is not deleted';
  end if;
  if exists (select 1 from object where id = v_container and deleted_at is not null) then
    raise exception 'restore the container first';
  end if;
  with recursive sub as (
    select id from object where id = p_obj
    union all
    select o.id from object o join sub s on o.container_id = s.id where o.deleted_at = v_ts
  )
  update object set deleted_at = null where id in (select id from sub);
  insert into op (actor, object_id, kind, old) values (actor(), p_obj, 'restore', to_jsonb(v_ts));
end $$;

-- ---------------------------------------------------------------------------
-- Schema changes of a user table notify like data changes, with the table itself
-- as the changed object: "<table_id> <container_id>".
-- ---------------------------------------------------------------------------

create function catalog_notify() returns trigger
language plpgsql security definer set search_path from current as $$
declare
  v_table uuid;
begin
  select owner_object into v_table from facet_def where id = new.facet_id;
  if v_table is not null then
    perform pg_notify('op',
      v_table::text || ' ' ||
      coalesce((select container_id::text from object where id = v_table), ''));
  end if;
  return null;
end $$;

create trigger column_def_notify after insert or update on column_def
  for each row execute function catalog_notify();

-- ---------------------------------------------------------------------------
-- Full-text search over documents. Queries must use the same expression:
--   to_tsvector('simple', title || ' ' || body) @@ websearch_to_tsquery('simple', $1)
-- ---------------------------------------------------------------------------

create index document_fts on document
  using gin (to_tsvector('simple', title || ' ' || body));

commit;
