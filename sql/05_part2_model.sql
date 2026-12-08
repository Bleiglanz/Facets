-- 05_part2_model.sql
-- Migration 4: the data model of part 2.
--   * five new system facets: channel, message, ticket, file, view
--   * notifications and read markers
--   * the root space for direct messages
--   * guards: what a message, a ticket number and a direct channel may never become
--   * the navigation view over the new facets
--   * the seeded ticket workflow, and an order for workflow states
-- The functions that work on these tables follow in 06_part2_functions.sql.
-- Run as the schema owner after 04_app.sql.

begin;

-- ---------------------------------------------------------------------------
-- New facets
-- ---------------------------------------------------------------------------

create table channel (
  object_id uuid primary key references object,
  name      text not null,
  topic     text not null default '',
  is_direct boolean not null default false
);
-- A direct channel is named after its two participants ("<lower id>:<higher id>"),
-- so there is exactly one per pair.
create unique index channel_direct_pair on channel (name) where is_direct;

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
  name       text   not null check (name <> ''),
  media_type text   not null,
  size       bigint not null check (size >= 0),
  sha256     bytea  not null check (octet_length(sha256) = 32)
);

create table saved_view (                   -- facet name: "view"
  object_id    uuid primary key references object,
  name         text not null,
  source       uuid not null references object,     -- a datatable, or a space for tickets
  source_facet int  not null references facet_def,  -- the row facet, or the ticket facet
  renderer     text not null check (renderer in ('grid', 'board', 'calendar', 'chart')),
  config       jsonb not null default '{}' check (jsonb_typeof(config) = 'object')
);

insert into facet_def (name, pg_table, is_system) values
  ('channel', 'channel',    true),
  ('message', 'message',    true),
  ('ticket',  'ticket',     true),
  ('file',    'file',       true),
  ('view',    'saved_view', true);

-- Messages have no logged columns: they are not logged per field.
insert into column_def (facet_id, name, pg_name, kind, role, is_system, target_facet) values
  (facet('channel'), 'Name',        'name',        'text',     'title',    true, null),
  (facet('channel'), 'Topic',       'topic',       'text',     null,       true, null),
  (facet('ticket'),  'Title',       'title',       'text',     'title',    true, null),
  (facet('ticket'),  'Description', 'description', 'richtext', 'body',     true, null),
  (facet('ticket'),  'Assignee',    'assignee',    'relation', 'assignee', true, facet('principal')),
  (facet('ticket'),  'Priority',    'priority',    'text',     null,       true, null),
  (facet('ticket'),  'Due',         'due',         'date',     'due',      true, null),
  (facet('file'),    'Name',        'name',        'text',     'title',    true, null),
  (facet('view'),    'Name',        'name',        'text',     'title',    true, null);

do $$
begin
  perform facet_secure(facet('channel'));
  perform facet_secure(facet('message'), false);   -- changed through functions only
  perform facet_secure(facet('ticket'));
  perform facet_secure(facet('file'),    false);
  perform facet_secure(facet('view'),    false);
end $$;

-- Paging messages by keyset: the ids are time-ordered.
create index object_container_id on object (container_id, id);
create index ticket_assignee on ticket (assignee);
create index file_sha256 on file (sha256);
create index saved_view_source on saved_view (source);

-- Full-text search. Queries must use the same expressions:
--   to_tsvector('simple', body) @@ websearch_to_tsquery('simple', $1)
--   to_tsvector('simple', title || ' ' || description) @@ websearch_to_tsquery('simple', $1)
create index message_fts on message using gin (to_tsvector('simple', body));
create index ticket_fts on ticket using gin (to_tsvector('simple', title || ' ' || description));

-- ---------------------------------------------------------------------------
-- Guards
-- ---------------------------------------------------------------------------

-- True when the statement runs inside one of the owner's functions and not as a direct
-- write of the application role.
create function in_owner_function(p_table oid) returns boolean
language sql stable set search_path from current as $$
  select current_user = (select pg_get_userbyid(relowner) from pg_class where oid = p_table)
$$;

-- A ticket keeps its number; its description changes only through richtext_save.
create function ticket_guard() returns trigger
language plpgsql set search_path from current as $$
begin
  if new.number <> old.number then
    raise exception 'a ticket keeps its number';
  end if;
  if new.description is distinct from old.description and not in_owner_function(tg_relid) then
    raise exception 'the description changes only through richtext_save';
  end if;
  return new;
end $$;

create trigger ticket_guard before update on ticket
  for each row execute function ticket_guard();

-- A channel stays direct or not, and a direct channel keeps the name that identifies its pair.
create function channel_guard() returns trigger
language plpgsql set search_path from current as $$
begin
  if new.is_direct <> old.is_direct then
    raise exception 'a channel cannot be turned into or out of a direct conversation';
  end if;
  if old.is_direct and new.name <> old.name then
    raise exception 'a direct conversation has no name of its own';
  end if;
  return new;
end $$;

create trigger channel_guard before update on channel
  for each row execute function channel_guard();

-- A message's rights are its container's: it can never become an override point.
create function acl_guard() returns trigger
language plpgsql security definer set search_path from current as $$
begin
  if new.owner_object is not null and exists (
       select 1 from object o where o.id = new.owner_object and o.facet_id = facet('message')) then
    raise exception 'a message cannot have permissions of its own';
  end if;
  return new;
end $$;

create trigger acl_guard before insert or update of owner_object on acl
  for each row execute function acl_guard();

-- ---------------------------------------------------------------------------
-- Notifications and read markers: private to their principal
-- ---------------------------------------------------------------------------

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

alter table notification enable row level security;
create policy notification_own on notification for all to app_user
  using (principal_id = app_principal())
  with check (principal_id = app_principal());
grant select, update (read_at) on notification to app_user;   -- inserted by owner code only

alter table read_marker enable row level security;
create policy read_marker_own on read_marker for all to app_user
  using (principal_id = app_principal())
  with check (principal_id = app_principal());
grant select, insert, update on read_marker to app_user;

-- The inbox updates live: every change tells the session of that principal, which listens
-- on its own principal id. Payload: "<principal_id> ".
create function notification_notify() returns trigger
language plpgsql security definer set search_path from current as $$
begin
  perform pg_notify('op', new.principal_id::text || ' ');
  return null;
end $$;

create trigger notification_notify after insert or update on notification
  for each row execute function notification_notify();

-- ---------------------------------------------------------------------------
-- Log: one more kind, for "made a ticket from this" on the source object
-- ---------------------------------------------------------------------------

alter table op drop constraint op_kind_check;
alter table op add constraint op_kind_check check (kind in
  ('create', 'set', 'text_version', 'delete', 'restore', 'move', 'state', 'acl', 'derive'));

-- ---------------------------------------------------------------------------
-- Navigation view, replaced with the same columns in the same order. The title also
-- covers channels, tickets, files and views. Messages and table rows stay out of it.
-- ---------------------------------------------------------------------------

create or replace view node with (security_invoker = true) as
select o.id,
       o.container_id,
       f.name as facet,
       coalesce(s.name, d.title, t.name, p.name, c.name, k.title, fl.name, v.name) as title,
       o.workflow_id,
       o.state_id,
       o.created_by,
       o.created_at,
       o.deleted_at
from object o
join facet_def f on f.id = o.facet_id and f.is_system and f.name <> 'message'
left join space      s  on s.object_id  = o.id
left join document   d  on d.object_id  = o.id
left join datatable  t  on t.object_id  = o.id
left join principal  p  on p.object_id  = o.id
left join channel    c  on c.object_id  = o.id
left join ticket     k  on k.object_id  = o.id
left join file       fl on fl.object_id = o.id
left join saved_view v  on v.object_id  = o.id;

-- ---------------------------------------------------------------------------
-- Workflow states get an order of their own (boards show them in it).
-- ---------------------------------------------------------------------------

alter table workflow_state add column position int not null default 0;
update workflow_state set position = id;

-- ---------------------------------------------------------------------------
-- Seed: the space for direct messages and the ticket workflow
-- ---------------------------------------------------------------------------

do $$
declare
  v_acl bigint;
  v_id  uuid := uuidv7();
  wf    int;
begin
  -- A root space nobody has rights on. Each channel in it is an override point that
  -- does not inherit, with rights for exactly its two participants.
  insert into acl default values returning id into v_acl;
  insert into object (id, facet_id, acl_id, created_by)
    values (v_id, facet('space'), v_acl, system_principal());
  insert into space (object_id, name) values (v_id, 'Direct messages');
  update acl set owner_object = v_id where id = v_acl;
  insert into core_ref (name, object_id) values ('direct', v_id);

  insert into workflow (name) values ('ticket') returning id into wf;
  insert into workflow_state (workflow_id, id, name, category, is_initial, position) values
    (wf, 1, 'open',        'open',   true,  1),
    (wf, 2, 'in progress', 'active', false, 2),
    (wf, 3, 'on hold',     'active', false, 3),
    (wf, 4, 'closed',      'done',   false, 4);
  insert into workflow_transition (workflow_id, from_state, to_state) values
    (wf, 1, 2), (wf, 1, 4), (wf, 2, 3), (wf, 3, 2), (wf, 2, 4), (wf, 4, 1);
  update facet_def set workflow_id = wf where name = 'ticket';
end $$;

commit;
