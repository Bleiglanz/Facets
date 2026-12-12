-- 02_facets.sql
-- Schema v2, part 2 of 3: the facets built on the core.
--   channel, message, ticket, file, view; notifications and read markers;
--   mentions and embeds; "make an X from this"; workflow editing.
-- Run as the schema owner after 01_core.sql.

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
) partition by range (object_id);     -- ids are time-ordered, so this is partitioning by time
create table message_default partition of message default;   -- safety net; see partitions_ensure()

create sequence ticket_number;
create table ticket (
  object_id   uuid primary key references object,
  number      bigint not null unique default nextval('ticket_number'),
  title       text not null,
  description text not null default '',     -- projection of the rich text
  priority    int references column_choice,   -- the assignee is a relation column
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
  (facet('ticket'),  'Priority',    'priority',    'choice',   null,       true, null),
  (facet('ticket'),  'Due',         'due',         'date',     'due',      true, null),
  (facet('file'),    'Name',        'name',        'text',     'title',    true, null),
  (facet('view'),    'Name',        'name',        'text',     'title',    true, null);

-- The priorities of a ticket are a choice column like any other.
insert into column_choice (column_id, label, color, position)
select c.id, v.label, v.color, v.position
from column_def c,
     (values ('low', 'gray', 1), ('normal', 'blue', 2), ('high', 'amber', 3), ('urgent', 'red', 4))
       as v (label, color, position)
where c.facet_id = facet('ticket') and c.pg_name = 'priority';

do $$
begin
  perform facet_secure(facet('channel'));
  perform facet_secure(facet('message'), false);   -- changed through functions only
  perform facet_secure(facet('ticket'));
  perform facet_secure(facet('file'),    false);
  perform facet_secure(facet('view'),    false);
end $$;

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
-- Internal helpers
-- ---------------------------------------------------------------------------

-- Whether a principal (directly, through a group, or as the master) holds a right on an acl.
create function principal_has_right(p_principal uuid, p_acl bigint, p_right int) returns boolean
language sql stable security definer set search_path from current as $$
  select p_principal = system_principal()
      or exists (select 1 from acl_effective e
                 where e.acl_id = p_acl
                   and e.rights & p_right <> 0
                   and (e.principal_id = p_principal
                        or e.principal_id in (select group_id from membership
                                              where member_id = p_principal)))
$$;

-- Notifies each of p_principals about p_obj, in one statement. Never the actor, never a
-- group as such, never someone who cannot read the object.
create function notification_add(p_principals uuid[], p_obj uuid, p_kind text) returns void
language sql security definer set search_path from current as $$
  insert into notification (principal_id, object_id, kind, actor)
  select distinct p.object_id, p_obj, p_kind, actor()
  from unnest(p_principals) x (id)
  join principal p on p.object_id = x.id and p.kind <> 'group'
  join object po on po.id = p.object_id and po.deleted_at is null
  join object o on o.id = p_obj
  where p.object_id <> actor()
    and principal_has_right(p.object_id, o.acl_id, 1)
$$;

-- The people behind a list of mentioned ids: users as they are, groups as their members.
-- Ids of other objects (linked pages) are dropped.
create function mention_people(p_targets uuid[]) returns uuid[]
language sql stable security definer set search_path from current as $$
  select coalesce(array_agg(distinct id), '{}')
  from (select p.object_id as id
        from unnest(p_targets) t (id) join principal p on p.object_id = t.id and p.kind <> 'group'
        union
        select m.member_id
        from unnest(p_targets) t (id) join membership m on m.group_id = t.id) s
$$;

-- Replaces the edges of one kind that start at (p_obj, p_column) by edges to p_targets.
-- A target the caller cannot read is skipped silently; an edge that exists already stays.
-- Returns the targets of the edges that are new.
create function refs_replace(p_obj uuid, p_column int, p_kind text, p_targets uuid[]) returns uuid[]
language plpgsql security definer set search_path from current as $$
declare
  v_targets uuid[] := coalesce(p_targets, '{}');
  v_new     uuid[];
begin
  delete from edge
  where src = p_obj and kind = p_kind and src_column is not distinct from p_column
    and not (dst = any (v_targets));
  with ins as (
    insert into edge (src, dst, kind, src_column)
    select distinct p_obj, o.id, p_kind, p_column
    from unnest(v_targets) t (id)
    join object o on o.id = t.id
    where o.deleted_at is null and o.id <> p_obj and has_right(o.acl_id, 1)
    on conflict do nothing
    returning dst)
  select coalesce(array_agg(dst), '{}') into v_new from ins;
  return v_new;
end $$;

-- ---------------------------------------------------------------------------
-- Channels and direct messages
-- ---------------------------------------------------------------------------

create function channel_create(p_container uuid, p_name text) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id uuid;
begin
  if not exists (select 1 from object o where o.id = p_container and o.facet_id = facet('space')) then
    raise exception 'channels live in spaces';
  end if;
  v_id := object_create(facet('channel'), p_container);   -- needs write on the container
  insert into channel (object_id, name) values (v_id, p_name);
  return v_id;
end $$;

-- The direct channel between the caller and p_other; created on first use, with rights 7
-- for exactly those two. Created by the system, so neither of them owns it.
create function dm_open(p_other uuid) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_me     uuid := app_principal();
  v_key    text;
  v_id     uuid;
  v_space  uuid;
  v_parent bigint;
  v_acl    bigint;
begin
  if v_me is null then
    perform deny();
  end if;
  if p_other = v_me then
    raise exception 'a direct conversation needs another person';
  end if;
  if not exists (select 1 from principal p join object o on o.id = p.object_id
                 where p.object_id = p_other and p.kind <> 'group' and o.deleted_at is null) then
    raise exception 'no such user';
  end if;
  v_key := least(v_me, p_other)::text || ':' || greatest(v_me, p_other)::text;
  perform pg_advisory_xact_lock(hashtextextended(v_key, 0));

  select object_id into v_id from channel where is_direct and name = v_key;
  if v_id is not null then
    return v_id;
  end if;

  select o.id, o.acl_id into strict v_space, v_parent
  from core_ref r join object o on o.id = r.object_id where r.name = 'direct';
  v_id := uuidv7();
  insert into acl (parent_id, inherits) values (v_parent, false) returning id into v_acl;
  insert into acl_entry (acl_id, principal_id, rights) values (v_acl, v_me, 7), (v_acl, p_other, 7);
  insert into object (id, facet_id, container_id, acl_id, created_by)
  values (v_id, facet('channel'), v_space, v_acl, system_principal());
  update acl set owner_object = v_id where id = v_acl;
  insert into channel (object_id, name, is_direct) values (v_id, v_key, true);
  insert into op (actor, object_id, kind) values (actor(), v_id, 'create');
  -- Nobody listens on the space of direct channels; tell the other side directly.
  perform pg_notify('op', p_other::text || ' ');
  return v_id;
end $$;

-- The caller's direct channels with the person on the other side.
create function dm_list()
returns table (channel_id uuid, other_id uuid, other_name text)
language sql stable security definer set search_path from current as $$
  select c.object_id, p.object_id, p.name
  from channel c
  join object o on o.id = c.object_id and o.deleted_at is null
  join acl a on a.owner_object = c.object_id
  join acl_entry me on me.acl_id = a.id and me.principal_id = app_principal()
  join acl_entry ot on ot.acl_id = a.id and ot.principal_id <> app_principal()
  join principal p on p.object_id = ot.principal_id
  where c.is_direct
$$;

-- ---------------------------------------------------------------------------
-- Messages: chat messages, comments and thread replies
-- ---------------------------------------------------------------------------

-- Posting needs the comment right (2), not write. p_content is validated by the server,
-- which also derives p_body and p_mentions from it.
create function message_post(
  p_container uuid, p_content jsonb, p_body text, p_mentions uuid[] default '{}'
) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  c        record;
  v_id     uuid;
  v_people uuid[];
  v_reply  uuid[];
begin
  select o.acl_id, o.container_id, o.created_by, f.name as facet, f.is_system into c
  from object o join facet_def f on f.id = o.facet_id
  where o.id = p_container and o.deleted_at is null;
  if not found or not has_right(c.acl_id, 2) then
    perform deny();
  end if;
  if c.is_system and c.facet not in ('channel', 'message', 'document', 'ticket', 'file') then
    raise exception 'messages cannot be posted here';
  end if;
  -- Threads are one level deep.
  if c.facet = 'message' and exists (
       select 1 from object p where p.id = c.container_id and p.facet_id = facet('message')) then
    raise exception 'a reply cannot be replied to';
  end if;

  v_id := object_create(facet('message'), p_container, null, 2);
  insert into message (object_id, content, body) values (v_id, p_content, p_body);

  v_people := mention_people(refs_replace(v_id, null, 'mention', p_mentions));
  perform notification_add(v_people, v_id, 'mention');

  -- A comment or a thread reply tells the creator of what is commented on and the authors
  -- of the earlier messages in the same thread. Channel messages rely on unread markers.
  if c.facet <> 'channel' then
    select array_agg(distinct x.id) into v_reply
    from (select c.created_by as id
          union
          select m.created_by from object m
          where m.container_id = p_container and m.facet_id = facet('message')
            and m.deleted_at is null and m.id <> v_id) x
    where not (x.id = any (v_people));
    perform notification_add(coalesce(v_reply, '{}'), v_id, 'reply');
  end if;
  return v_id;
end $$;

-- Only the author edits. One "set" entry without payload marks the edit in the log.
create function message_edit(
  p_obj uuid, p_content jsonb, p_body text, p_mentions uuid[] default '{}'
) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl    bigint;
  v_author uuid;
begin
  select o.acl_id, o.created_by into v_acl, v_author
  from object o where o.id = p_obj and o.facet_id = facet('message') and o.deleted_at is null;
  if not found or v_author is distinct from app_principal() or not has_right(v_acl, 2) then
    perform deny();
  end if;
  update message set content = p_content, body = p_body, edited_at = now() where object_id = p_obj;
  perform notification_add(mention_people(refs_replace(p_obj, null, 'mention', p_mentions)),
                           p_obj, 'mention');
  insert into op (actor, object_id, kind) values (actor(), p_obj, 'set');
end $$;

-- The author deletes their own message; whoever administers the place it was posted in
-- deletes any. Replies and attachments go with it, under one timestamp.
create function message_delete(p_obj uuid) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl       bigint;
  v_author    uuid;
  v_container uuid;
  v_place     uuid;
  v_ts        timestamptz := clock_timestamp();
begin
  select o.acl_id, o.created_by, o.container_id into v_acl, v_author, v_container
  from object o where o.id = p_obj and o.facet_id = facet('message') and o.deleted_at is null;
  if not found then
    perform deny();
  end if;
  -- For a reply the place is where its thread was started.
  select case when p.facet_id = facet('message') then p.container_id else p.id end into v_place
  from object p where p.id = v_container;
  if not ((v_author = app_principal() and has_right(v_acl, 1)) or can(v_place, 8)) then
    perform deny();
  end if;
  with recursive sub as (
    select id from object where id = p_obj
    union all
    select o.id from object o join sub s on o.container_id = s.id where o.deleted_at is null
  )
  update object set deleted_at = v_ts, deleted_by = actor() where id in (select id from sub);
  insert into op (actor, object_id, kind, new) values (actor(), p_obj, 'delete', to_jsonb(v_ts));
end $$;

-- ---------------------------------------------------------------------------
-- Tickets
-- ---------------------------------------------------------------------------

-- Starts in the initial state of the workflow that applies in the container.
create function ticket_create(p_container uuid, p_title text) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id uuid;
begin
  if not exists (select 1 from object o where o.id = p_container and o.facet_id = facet('space')) then
    raise exception 'tickets live in spaces';
  end if;
  v_id := object_create(facet('ticket'), p_container);   -- needs write on the container
  insert into ticket (object_id, title, priority)
  values (v_id, p_title,
          (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
           where c.facet_id = facet('ticket') and c.pg_name = 'priority' and ch.label = 'normal'));
  return v_id;
end $$;



create function ticket_state_changed() returns trigger
language plpgsql security definer set search_path from current as $$
begin
  if new.facet_id = facet('ticket') then
    perform notification_add(
      array[new.created_by] || coalesce((
        select array_agg(e.dst)
        from edge e join column_def c on c.id = e.src_column
        where e.src = new.id and c.role = 'assignee'), '{}'),
      new.id, 'state');
  end if;
  return null;
end $$;

create trigger ticket_state_changed after update of state_id on object
  for each row when (old.state_id is distinct from new.state_id)
  execute function ticket_state_changed();

-- ---------------------------------------------------------------------------
-- Files. The server stores the content and registers it here.
-- ---------------------------------------------------------------------------

-- Needs write on the container; comment suffices when the container is the caller's own
-- message (an attachment).
create function file_create(
  p_container uuid, p_name text, p_media_type text, p_size bigint, p_sha256 bytea
) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  c    record;
  v_id uuid;
begin
  select o.acl_id, o.container_id, o.created_by, o.facet_id into c
  from object o where o.id = p_container and o.deleted_at is null;
  if not found then
    perform deny();
  end if;
  if not (has_right(c.acl_id, 4)
          or (c.facet_id = facet('message') and c.created_by = app_principal()
              and has_right(c.acl_id, 2))) then
    perform deny();
  end if;
  v_id := object_create(facet('file'), p_container, null, 0);   -- rights checked above
  insert into file (object_id, name, media_type, size, sha256)
  values (v_id, p_name, p_media_type, p_size, p_sha256);
  if c.facet_id = facet('message') then
    -- Whoever shows the message learns that it has an attachment now.
    perform pg_notify('op', p_container::text || ' ' || coalesce(c.container_id::text, ''));
  end if;
  return v_id;
end $$;

-- ---------------------------------------------------------------------------
-- Saved views
-- ---------------------------------------------------------------------------

-- The source is a table (with its row facet) or a space (with the ticket facet).
create function view_create(
  p_container uuid, p_name text, p_source uuid, p_source_facet int, p_renderer text, p_config jsonb
) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id uuid;
begin
  if not exists (select 1 from object o
                 where o.id = p_source and o.deleted_at is null and has_right(o.acl_id, 1)) then
    perform deny();
  end if;
  if not (exists (select 1 from datatable d
                  where d.object_id = p_source and d.row_facet = p_source_facet)
          or (p_source_facet = facet('ticket')
              and exists (select 1 from space s where s.object_id = p_source))) then
    raise exception 'a view shows the rows of a table or the tickets of a space';
  end if;
  v_id := object_create(facet('view'), p_container);   -- needs write on the container
  insert into saved_view (object_id, name, source, source_facet, renderer, config)
  values (v_id, p_name, p_source, p_source_facet, p_renderer, coalesce(p_config, '{}'));
  return v_id;
end $$;

create function view_update(p_obj uuid, p_name text, p_renderer text, p_config jsonb) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl bigint;
begin
  select o.acl_id into v_acl
  from object o where o.id = p_obj and o.facet_id = facet('view') and o.deleted_at is null;
  if not found or not has_right(v_acl, 4) then
    perform deny();
  end if;
  update saved_view set name = p_name, renderer = p_renderer, config = coalesce(p_config, '{}')
  where object_id = p_obj;
  insert into op (actor, object_id, kind) values (actor(), p_obj, 'set');
end $$;

-- ---------------------------------------------------------------------------
-- Rich text with references
-- The collaboration server extracts the ids from the document and calls this instead of
-- richtext_save.
-- ---------------------------------------------------------------------------

create function richtext_save_refs(
  p_obj uuid, p_column int, p_state bytea, p_text text, p_mentions uuid[], p_embeds uuid[]
) returns void
language plpgsql security definer set search_path from current as $$
begin
  perform richtext_save(p_obj, p_column, p_state, p_text);   -- needs write
  perform notification_add(mention_people(refs_replace(p_obj, p_column, 'mention', p_mentions)),
                           p_obj, 'mention');
  perform refs_replace(p_obj, p_column, 'embed', p_embeds);
end $$;

-- ---------------------------------------------------------------------------
-- "Make an X from this"
-- Supported: message to ticket, message to document, document to ticket, ticket to
-- document, table row to ticket. The source is left as it is.
-- ---------------------------------------------------------------------------

create function object_derive(p_src uuid, p_target_facet int, p_container uuid) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  s        record;
  v_target text;
  v_title  text;
  v_text   text := '';
  v_col    int;          -- the rich-text column of the source
  v_pg     text;
  v_state  bytea;
  v_id     uuid;
  v_dst    int;          -- the rich-text column of the new object
begin
  select o.acl_id, f.id as facet_id, f.name as facet, f.is_system, f.pg_table into s
  from object o join facet_def f on f.id = o.facet_id
  where o.id = p_src and o.deleted_at is null;
  if not found or not has_right(s.acl_id, 1) then
    perform deny();
  end if;
  select name into v_target from facet_def where id = p_target_facet;
  if not coalesce(
       (s.facet = 'message'  and v_target in ('ticket', 'document'))
    or (s.facet = 'document' and v_target = 'ticket')
    or (s.facet = 'ticket'   and v_target = 'document')
    or (not s.is_system      and v_target = 'ticket'), false) then
    raise exception 'this cannot be made from that';
  end if;

  -- Title: the source's title, its primary column, or its first line.
  if s.facet = 'message' then
    select body into v_text from message where object_id = p_src;
    v_title := left(split_part(btrim(v_text, E' \n\r\t'), E'\n', 1), 200);
  elsif s.facet = 'document' then
    select title, body into v_title, v_text from document where object_id = p_src;
    v_col := (select id from column_def where facet_id = s.facet_id and pg_name = 'body');
  elsif s.facet = 'ticket' then
    select title, description into v_title, v_text from ticket where object_id = p_src;
    v_col := (select id from column_def where facet_id = s.facet_id and pg_name = 'description');
  else
    select pg_name into v_pg from column_def
    where facet_id = s.facet_id and kind = 'text' and dropped_at is null order by id limit 1;
    if v_pg is not null then
      execute format('select %I from %I where object_id = $1', v_pg, s.pg_table)
        into v_title using p_src;
    end if;
    select id, pg_name into v_col, v_pg from column_def
    where facet_id = s.facet_id and kind = 'richtext' and dropped_at is null order by id limit 1;
    if v_col is not null then
      execute format('select coalesce(%I, '''') from %I where object_id = $1', v_pg, s.pg_table)
        into v_text using p_src;
    end if;
  end if;
  if coalesce(btrim(v_title), '') = '' then
    v_title := 'Untitled';
  end if;

  -- The creators check write on the container.
  if v_target = 'ticket' then
    v_id  := ticket_create(p_container, v_title);
    v_dst := (select id from column_def where facet_id = p_target_facet and pg_name = 'description');
  else
    v_id  := document_create(p_container, v_title);
    v_dst := (select id from column_def where facet_id = p_target_facet and pg_name = 'body');
  end if;

  -- The body: a fork of the stored state with its projection, or the projection alone.
  if v_col is not null then
    select state into v_state from richtext_state where object_id = p_src and column_id = v_col;
  end if;
  if v_state is not null then
    insert into richtext_state (object_id, column_id, state) values (v_id, v_dst, v_state);
  end if;
  if coalesce(v_text, '') <> '' then
    if v_target = 'ticket' then
      update ticket set description = v_text where object_id = v_id;
    else
      update document set body = v_text where object_id = v_id;
    end if;
  end if;

  insert into edge (src, dst, kind) values (v_id, p_src, 'derived');
  insert into op (actor, object_id, kind, new) values (actor(), p_src, 'derive', to_jsonb(v_id));
  return v_id;
end $$;

-- ---------------------------------------------------------------------------
-- Workflows (the master edits them)
-- ---------------------------------------------------------------------------

-- p_def: { "id": 3,                      -- absent or null: a new workflow
--          "name": "ticket",
--          "states": [ { "id": 1, "name": "open", "category": "open", "initial": true },
--                      { "name": "blocked", "category": "active" } ],   -- no id: a new state
--          "transitions": [ { "from": "open", "to": "blocked", "right": 4 } ] }
-- States keep their ids; their order is the order given. Transitions are replaced.
-- A state that any object is in cannot be removed.
create function workflow_save(p_def jsonb) returns int
language plpgsql security definer set search_path from current as $$
declare
  v_id    int := (p_def ->> 'id')::int;
  v_name  text := btrim(coalesce(p_def ->> 'name', ''));
  v_keep  int[];
  r       record;
  n       bigint;
  v_state int;
begin
  if not is_master() then
    perform deny();
  end if;
  if v_name = '' then
    raise exception 'a workflow needs a name';
  end if;
  if jsonb_typeof(p_def -> 'states') is distinct from 'array'
     or jsonb_array_length(p_def -> 'states') = 0 then
    raise exception 'a workflow needs at least one state';
  end if;
  if (select count(*) from jsonb_array_elements(p_def -> 'states') s
      where coalesce((s ->> 'initial')::boolean, false)) <> 1 then
    raise exception 'exactly one state must be the initial one';
  end if;
  if exists (select 1 from jsonb_array_elements(p_def -> 'states') s
             where btrim(coalesce(s ->> 'name', '')) = '') then
    raise exception 'every state needs a name';
  end if;
  if (select count(distinct btrim(s ->> 'name')) from jsonb_array_elements(p_def -> 'states') s)
     <> jsonb_array_length(p_def -> 'states') then
    raise exception 'state names must be different';
  end if;

  if v_id is null then
    insert into workflow (name) values (v_name) returning id into v_id;
  else
    update workflow set name = v_name where id = v_id;
    if not found then
      raise exception 'no such workflow';
    end if;
  end if;

  select coalesce(array_agg((s ->> 'id')::int), '{}') into v_keep
  from jsonb_array_elements(p_def -> 'states') s where s ->> 'id' is not null;
  if exists (select 1 from unnest(v_keep) k
             where not exists (select 1 from workflow_state where workflow_id = v_id and id = k)) then
    raise exception 'unknown state id';
  end if;

  for r in select id, name from workflow_state
           where workflow_id = v_id and not (id = any (v_keep)) loop
    select count(*) into n from object where workflow_id = v_id and state_id = r.id;
    if n > 0 then
      raise exception 'the state "%" is in use by % object(s) and cannot be removed', r.name, n;
    end if;
  end loop;

  delete from workflow_transition where workflow_id = v_id;
  delete from workflow_state where workflow_id = v_id and not (id = any (v_keep));
  -- Out of the way of the unique name and the single initial state while they change.
  update workflow_state set name = '~' || id, is_initial = false where workflow_id = v_id;

  for r in select s.value as s, s.ordinality as pos
           from jsonb_array_elements(p_def -> 'states') with ordinality s loop
    if r.s ->> 'id' is not null then
      update workflow_state
      set name = btrim(r.s ->> 'name'), category = r.s ->> 'category',
          is_initial = coalesce((r.s ->> 'initial')::boolean, false), position = r.pos
      where workflow_id = v_id and id = (r.s ->> 'id')::int;
    else
      select coalesce(max(id), 0) + 1 into v_state from workflow_state where workflow_id = v_id;
      insert into workflow_state (workflow_id, id, name, category, is_initial, position)
      values (v_id, v_state, btrim(r.s ->> 'name'), r.s ->> 'category',
              coalesce((r.s ->> 'initial')::boolean, false), r.pos);
    end if;
  end loop;

  for r in select t.value as t from jsonb_array_elements(coalesce(p_def -> 'transitions', '[]')) t loop
    if coalesce((r.t ->> 'right')::int, 4) not in (1, 2, 4, 8) then
      raise exception 'the right of a transition is read, comment, write or admin';
    end if;
    if (select count(*) from workflow_state
        where workflow_id = v_id and name in (btrim(r.t ->> 'from'), btrim(r.t ->> 'to'))) <> 2 then
      raise exception 'a transition needs two different, known states';
    end if;
    insert into workflow_transition (workflow_id, from_state, to_state, required_right)
    select v_id, a.id, b.id, coalesce((r.t ->> 'right')::int, 4)
    from workflow_state a, workflow_state b
    where a.workflow_id = v_id and a.name = btrim(r.t ->> 'from')
      and b.workflow_id = v_id and b.name = btrim(r.t ->> 'to')
    on conflict do nothing;
  end loop;
  return v_id;
end $$;

-- The facets whose objects can have a workflow: documents, tickets and user tables.
create function facet_takes_workflow(p_facet int) returns boolean
language sql stable security definer set search_path from current as $$
  select exists (select 1 from facet_def
                 where id = p_facet and (not is_system or name in ('document', 'ticket')))
$$;

-- The default workflow of a facet or user table; null removes it. An object's workflow is
-- fixed at creation, so this affects only objects created afterwards.
create function facet_set_workflow(p_facet int, p_workflow int) returns void
language plpgsql security definer set search_path from current as $$
declare
  f facet_def;
begin
  select * into f from facet_def where id = p_facet;
  if not found then
    raise exception 'no such facet';
  end if;
  if f.is_system then
    if not is_master() then
      perform deny();
    end if;
  elsif not can(f.owner_object, 8) then
    perform deny();
  end if;
  if not facet_takes_workflow(p_facet) then
    raise exception 'objects of this kind have no workflow';
  end if;
  update facet_def set workflow_id = p_workflow where id = p_facet;
  if f.owner_object is not null then
    perform pg_notify('op', f.owner_object::text || ' ' ||
      coalesce((select container_id::text from object where id = f.owner_object), ''));
  end if;
end $$;

-- An override for one facet in a space (and everything below it); null removes it.
-- Like the default, it affects only objects created afterwards.
create function container_workflow_set(p_container uuid, p_facet int, p_workflow int) returns void
language plpgsql security definer set search_path from current as $$
begin
  if not can(p_container, 8) then
    perform deny();
  end if;
  if not exists (select 1 from space where object_id = p_container) then
    raise exception 'workflows are overridden in spaces';
  end if;
  if not facet_takes_workflow(p_facet) then
    raise exception 'objects of this kind have no workflow';
  end if;
  if p_workflow is null then
    delete from container_workflow where container_id = p_container and facet_id = p_facet;
  else
    insert into container_workflow (container_id, facet_id, workflow_id)
    values (p_container, p_facet, p_workflow)
    on conflict (container_id, facet_id) do update set workflow_id = excluded.workflow_id;
  end if;
end $$;

-- Internal functions: not callable by the application role.
revoke execute on function
  principal_has_right(uuid, bigint, int),
  notification_add(uuid[], uuid, text),
  mention_people(uuid[]),
  refs_replace(uuid, int, text, uuid[])
from public;

-- How many people can read an object: users with the read right, directly or through a
-- group. The master is not counted. Only for callers who can read the object themselves;
-- it tells them a number, never who.
create function reader_count(p_obj uuid) returns int
language plpgsql stable security definer set search_path from current as $$
declare
  v_acl bigint;
begin
  select acl_id into v_acl from object where id = p_obj and deleted_at is null;
  if not found or not has_right(v_acl, 1) then
    perform deny();
  end if;
  return (
    select count(*)::int
    from principal p join object o on o.id = p.object_id
    where p.kind = 'user' and o.deleted_at is null
      and p.object_id <> system_principal()
      and principal_has_right(p.object_id, v_acl, 1));
end $$;

-- ---------------------------------------------------------------------------
-- Partitions for the coming months, before the first row is written
-- ---------------------------------------------------------------------------

do $$
begin
  perform partitions_ensure(3);
end $$;

commit;
