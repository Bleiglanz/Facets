-- Facets: the database fixes of the security review (docs/security-review-results.md).
--
-- Every section names the finding (F) or decision (D) it answers. Functions of
-- 01_core.sql, 02_facets.sql, 05_tags.sql and 06_templates.sql are replaced here, never
-- edited there. Run as the schema owner, after 06_templates.sql.

set search_path = facets, public;

-- ---------------------------------------------------------------------------
-- D3. Whoever administers a place keeps that right on everything inside it.
-- An access list that does not inherit still takes over the entries of its parent that
-- carry the admin right. A page that its creator restricts to themselves stays visible
-- to the administrators of the space around it, and they can take it back.
-- ---------------------------------------------------------------------------

create or replace function acl_recompute(p_acl bigint) returns void
language plpgsql security definer set search_path from current as $$
declare
  c bigint;
begin
  delete from acl_effective where acl_id = p_acl;
  insert into acl_effective (acl_id, principal_id, rights)
  select p_acl, principal_id, bit_or(rights)
  from (select principal_id, rights from acl_entry where acl_id = p_acl
        union all
        select e.principal_id, e.rights
        from acl a join acl_effective e on e.acl_id = a.parent_id
        where a.id = p_acl and (a.inherits or e.rights & 8 <> 0)) x
  group by principal_id;
  for c in select id from acl where parent_id = p_acl loop
    perform acl_recompute(c);
  end loop;
end $$;

-- Once for what exists: from every root down.
do $$
declare
  r bigint;
begin
  for r in select id from acl where parent_id is null loop
    perform acl_recompute(r);
  end loop;
end $$;

-- ---------------------------------------------------------------------------
-- F2. A move that changes who has which rights on the object is a change of its
-- permissions and needs the admin right on it (which its creator has while they can
-- write it). Write on both ends is enough only where the access list stays the same.
-- F18. Rights are checked before anything else is said about the object.
-- ---------------------------------------------------------------------------

create or replace function object_move(p_obj uuid, p_container uuid) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_old_container uuid;
  v_old_acl bigint;
  v_new_acl bigint;
  v_own_acl bigint;
  v_own_parent bigint;
begin
  select container_id, acl_id into v_old_container, v_old_acl from object where id = p_obj;
  if not found or not has_right(v_old_acl, 4) then
    perform deny();
  end if;
  select acl_id into v_new_acl from object where id = p_container and deleted_at is null;
  if not found or not has_right(v_new_acl, 4) then
    perform deny();
  end if;
  perform object_guard_structural(p_obj);
  if v_old_container is null then
    raise exception 'root objects cannot be moved';
  end if;

  select id, parent_id into v_own_acl, v_own_parent from acl where owner_object = p_obj;
  if (case when v_own_acl is null then v_old_acl <> v_new_acl
           else v_own_parent is distinct from v_new_acl end)
     and not can(p_obj, 8) then
    perform deny();
  end if;

  update object set container_id = p_container where id = p_obj;   -- object_guard checks cycles

  if v_own_acl is not null then
    update acl set parent_id = v_new_acl where id = v_own_acl;
  elsif v_old_acl <> v_new_acl then
    perform acl_rematerialize(p_obj, v_old_acl, v_new_acl);
  end if;

  insert into op (actor, object_id, kind, old, new)
  values (actor(), p_obj, 'move', to_jsonb(v_old_container), to_jsonb(p_container));
end $$;

-- ---------------------------------------------------------------------------
-- F13. The spaces the workspace is built on (core_ref) cannot be put into the trash, by
-- anyone. F18: rights first.
-- ---------------------------------------------------------------------------

create or replace function object_delete(p_obj uuid) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl bigint;
  v_ts  timestamptz := clock_timestamp();
begin
  select acl_id into v_acl from object where id = p_obj and deleted_at is null;
  if not found or not has_right(v_acl, 4) then
    perform deny();
  end if;
  perform object_guard_structural(p_obj);
  if exists (select 1 from core_ref where object_id = p_obj) then
    raise exception 'this space belongs to the workspace and cannot be deleted';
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
-- F6. The log entries of permission changes say who had which rights, now and before.
-- They are read with the admin right, like acl_list.
-- ---------------------------------------------------------------------------

drop policy op_select on op;
create policy op_select on op for select to app_user
  using (exists (select 1 from object o where o.id = object_id)
         and (kind <> 'acl' or can(object_id, 8)));

-- ---------------------------------------------------------------------------
-- F18. Rights first: a function says nothing about an object, not even that its input
-- is wrong for it, before the caller has shown the right to use it there.
-- ---------------------------------------------------------------------------

create or replace function acl_override(p_obj uuid) returns bigint
language plpgsql security definer set search_path from current as $$
declare
  v_old bigint;
  v_new bigint;
begin
  if not can(p_obj, 8) then
    perform deny();
  end if;
  select id into v_new from acl where owner_object = p_obj;
  if v_new is not null then
    return v_new;
  end if;
  select acl_id into strict v_old from object where id = p_obj;
  insert into acl (parent_id, owner_object) values (v_old, p_obj) returning id into v_new;
  perform acl_rematerialize(p_obj, v_old, v_new);
  insert into op (actor, object_id, kind, new) values (actor(), p_obj, 'acl', '"override"');
  return v_new;
end $$;

create or replace function object_set_state(p_obj uuid, p_state text) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_acl   bigint;
  v_wf    int;
  v_from  int;
  v_to    int;
  v_right int;
begin
  select acl_id, workflow_id, state_id into v_acl, v_wf, v_from
  from object where id = p_obj and deleted_at is null;
  if not found or not has_right(v_acl, 1) then
    perform deny();
  end if;
  select id into v_to from workflow_state where workflow_id = v_wf and name = p_state;
  if v_to is null then
    raise exception 'unknown state %', p_state;
  end if;
  select required_right into v_right from workflow_transition
  where workflow_id = v_wf and from_state = v_from and to_state = v_to;
  if not found then
    raise exception 'transition not allowed';
  end if;
  if not has_right(v_acl, v_right) then
    perform deny();
  end if;
  update object set state_id = v_to where id = p_obj;
  insert into op (actor, object_id, kind, old, new)
  values (actor(), p_obj, 'state', to_jsonb(v_from), to_jsonb(v_to));
end $$;

-- Whether the caller may write in p_container; raises otherwise, for an unknown, a
-- deleted and an unwritable container alike.
create function container_write_guard(p_container uuid) returns void
language plpgsql stable security definer set search_path from current as $$
begin
  if not exists (select 1 from object o
                 where o.id = p_container and o.deleted_at is null and has_right(o.acl_id, 4)) then
    perform deny();
  end if;
end $$;

create or replace function channel_create(p_container uuid, p_name text) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id uuid;
begin
  perform container_write_guard(p_container);
  if not exists (select 1 from object o where o.id = p_container and o.facet_id = facet('space')) then
    raise exception 'channels live in spaces';
  end if;
  v_id := object_create(facet('channel'), p_container);
  insert into channel (object_id, name) values (v_id, p_name);
  return v_id;
end $$;

create or replace function ticket_create(p_container uuid, p_title text) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id uuid;
begin
  perform container_write_guard(p_container);
  if not exists (select 1 from object o where o.id = p_container and o.facet_id = facet('space')) then
    raise exception 'tickets live in spaces';
  end if;
  v_id := object_create(facet('ticket'), p_container);
  insert into ticket (object_id, title, priority)
  values (v_id, p_title,
          (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
           where c.facet_id = facet('ticket') and c.pg_name = 'priority' and ch.label = 'normal'));
  return v_id;
end $$;

create or replace function tag_create(p_container uuid, p_name text, p_color text default 'gray') returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id   uuid;
  v_name text := btrim(coalesce(p_name, ''));
begin
  perform container_write_guard(p_container);
  if not exists (select 1 from object o where o.id = p_container and o.facet_id = facet('space')) then
    raise exception 'tags live in spaces';
  end if;
  perform pg_advisory_xact_lock(hashtextextended('tag ' || p_container::text || ' ' || lower(v_name), 0));
  select object_id into v_id from tag
  where space = p_container and lower(name) = lower(v_name) and live;
  if v_id is not null then
    return v_id;
  end if;
  v_id := object_create(facet('tag'), p_container);
  insert into tag (object_id, name, color, space)
  values (v_id, v_name, coalesce(p_color, 'gray'), p_container);
  return v_id;
end $$;

create or replace function row_create(p_table uuid, p_vals jsonb default '{}') returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_facet int;
  v_t     text;
  v_id    uuid;
  v_phys  jsonb;
  r       record;
begin
  perform container_write_guard(p_table);
  select d.row_facet, f.pg_table into v_facet, v_t
  from datatable d join facet_def f on f.id = d.row_facet
  where d.object_id = p_table;
  if not found then
    raise exception 'rows live in tables';
  end if;

  if exists (select 1 from jsonb_object_keys(p_vals) as k (key)
             where not exists (select 1 from column_def c
                               where c.facet_id = v_facet and c.name = k.key
                                 and c.dropped_at is null)) then
    raise exception 'unknown column in %', p_vals;
  end if;

  select coalesce(jsonb_object_agg(c.pg_name, v.value), '{}') into v_phys
  from jsonb_each(p_vals) v
  join column_def c on c.facet_id = v_facet and c.name = v.key and c.dropped_at is null
                   and c.kind not in ('relation', 'file');

  v_id := object_create(v_facet, p_table);
  execute format('insert into %I select * from jsonb_populate_record(null::%I, $1)', v_t, v_t)
    using v_phys || jsonb_build_object('object_id', v_id);

  for r in select c.id, v.value
           from jsonb_each(p_vals) v
           join column_def c on c.facet_id = v_facet and c.name = v.key and c.dropped_at is null
                            and c.kind in ('relation', 'file') loop
    perform relation_set(v_id, r.id,
      case jsonb_typeof(r.value)
        when 'array' then array(select jsonb_array_elements_text(r.value)::uuid)
        when 'null'  then '{}'::uuid[]
        else array[(r.value #>> '{}')::uuid]
      end);
  end loop;
  return v_id;
end $$;

-- Partitions are made by the master (the application at start and once a day), for at
-- most two years ahead.
create or replace function partitions_ensure(p_months int default 3) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_base timestamp := date_trunc('month', now() at time zone 'utc');   -- month arithmetic in UTC
  m      timestamptz;
  m_next timestamptz;
  n      text;
begin
  if not is_master() then
    perform deny();
  end if;
  if p_months is null or p_months not between 0 and 24 then
    raise exception 'between 0 and 24 months ahead';
  end if;
  for i in 0 .. p_months loop
    m      := (v_base + make_interval(months => i)) at time zone 'utc';
    m_next := (v_base + make_interval(months => i + 1)) at time zone 'utc';
    n := 'op_' || to_char(m at time zone 'utc', 'YYYY_MM');
    if to_regclass(n) is null then
      begin
        execute format('create table %I partition of op for values from (%L) to (%L)',
                       n, m, m_next);
      exception when check_violation then
        raise warning 'log rows of % are in the default partition; the month stays there',
                      to_char(m at time zone 'utc', 'YYYY-MM');
      end;
    end if;
    if to_regclass('message') is not null then
      n := 'message_' || to_char(m at time zone 'utc', 'YYYY_MM');
      if to_regclass(n) is null then
        begin
          execute format('create table %I partition of message for values from (%L) to (%L)',
                         n, uuid_floor(m), uuid_floor(m_next));
        exception when check_violation then
          raise warning 'messages of % are in the default partition; the month stays there',
                        to_char(m at time zone 'utc', 'YYYY-MM');
        end;
      end if;
    end if;
  end loop;
end $$;

-- ---------------------------------------------------------------------------
-- F19. Rich text changes only through richtext_save, for every table that has such a
-- column: documents and user tables get the guard that tickets have.
-- ---------------------------------------------------------------------------

-- The argument is the facet of the table.
create function richtext_guard() returns trigger
language plpgsql set search_path from current as $$
declare
  c record;
  o jsonb;
  n jsonb;
begin
  if in_owner_function(tg_relid) then
    return new;
  end if;
  for c in select pg_name from column_def
           where facet_id = tg_argv[0]::int and kind = 'richtext' and dropped_at is null loop
    if o is null then
      o := to_jsonb(old);
      n := to_jsonb(new);
    end if;
    if o -> c.pg_name is distinct from n -> c.pg_name then
      raise exception 'rich text changes only through richtext_save';
    end if;
  end loop;
  return new;
end $$;

do $$
declare
  f record;
begin
  for f in select id, pg_table from facet_def where name = 'document' or not is_system loop
    execute format(
      'create trigger %I before update on %I for each row execute function richtext_guard(%L)',
      f.pg_table || '_richtext', f.pg_table, f.id);
  end loop;
end $$;

-- Tables made from now on get the guard with the rest of their protection.
create or replace function facet_secure(p_facet int, p_updatable boolean default true) returns void
language plpgsql security definer set search_path from current as $$
declare
  t text;
begin
  select pg_table into strict t from facet_def where id = p_facet;
  execute format('alter table %I enable row level security', t);
  execute format(
    'create policy %I on %I for select to app_user
       using (exists (select 1 from object o where o.id = object_id))',
    t || '_select', t);
  execute format('grant select on %I to app_user', t);
  if p_updatable then
    execute format(
      'create policy %I on %I for update to app_user
         using (exists (select 1 from object o
                        where o.id = object_id
                          and ((select is_master())
                               or o.acl_id = any ((select acls_with(4))::bigint[]))))',
      t || '_update', t);
    execute format('grant update on %I to app_user', t);
    execute format(
      'create trigger %I before update on %I for each row execute function richtext_guard(%L)',
      t || '_richtext', t, p_facet);
  end if;
  execute format(
    'create trigger %I after insert or update on %I
       for each row execute function facet_row_changed(%L)',
    t || '_changed', t, p_facet);
end $$;

-- ---------------------------------------------------------------------------
-- D2. No answer about an object the caller cannot read.
-- ---------------------------------------------------------------------------

-- The two tree helpers are for the owner's functions only.
revoke execute on function object_within(uuid, uuid), workflow_for(int, uuid) from public;

-- The workflow that applies to new objects of a facet in a container the caller can
-- read; for any other container the facet's default, as for one that does not exist.
create function workflow_in(p_facet int, p_container uuid) returns int
language sql stable security definer set search_path from current as $$
  select case
    when exists (select 1 from object o where o.id = p_container and has_right(o.acl_id, 1))
      then workflow_for(p_facet, p_container)
    else (select workflow_id from facet_def where id = p_facet)
  end
$$;

-- Is the object a template, a blueprint, or part of one? False for what the caller
-- cannot read.
create or replace function in_templates(p_obj uuid) returns boolean
language sql stable security definer set search_path from current as $$
  select exists (select 1 from object o where o.id = p_obj and has_right(o.acl_id, 1))
     and object_within(p_obj, (select object_id from core_ref where name = 'templates'))
$$;

-- A read marker is set on what the caller can read.
drop policy read_marker_own on read_marker;
create policy read_marker_own on read_marker for all to app_user
  using (principal_id = app_principal())
  with check (principal_id = app_principal()
              and exists (select 1 from object o where o.id = read_marker.container_id));

-- The workflow overrides of a space are read with the space.
alter table container_workflow enable row level security;
create policy container_workflow_select on container_workflow for select to app_user
  using (exists (select 1 from object o where o.id = container_workflow.container_id));

-- A saved view names its source: it is read by those who can read both.
drop policy saved_view_select on saved_view;
create policy saved_view_select on saved_view for select to app_user
  using (exists (select 1 from object o where o.id = object_id)
         and exists (select 1 from object s where s.id = source));

-- ---------------------------------------------------------------------------
-- F3. The plain-text body of a message names people, never linked objects: their titles
-- may be restricted, and the body is shown where the message is not (search, excerpts,
-- the inbox). The application writes bodies this way from now on; the bodies that exist
-- are written again here.
-- ---------------------------------------------------------------------------

create function message_mention_text(p_id uuid) returns text
language sql stable security definer set search_path from current as $$
  select coalesce(
    (select '@' || p.name from principal p where p.object_id = p_id),
    (select '[' || case f.name when 'datatable' then 'table' else f.name end || ']'
     from object o join facet_def f on f.id = o.facet_id where o.id = p_id),
    '@someone')
$$;

-- One line per block, list items prefixed with "- "; the same projection as the
-- application's (src/model/content.rs).
create function message_body_lines(p_blocks jsonb, p_prefix text) returns text[]
language plpgsql stable security definer set search_path from current as $$
declare
  b     jsonb;
  i     jsonb;
  it    jsonb;
  s     text;
  v_out text[] := '{}';
  v_in  text[];
  k     int;
begin
  for b in select e.value from jsonb_array_elements(
             case when jsonb_typeof(p_blocks) = 'array' then p_blocks else '[]' end)
             with ordinality e order by e.ordinality loop
    case b ->> 'type'
      when 'paragraph' then
        s := p_prefix;
        for i in select e.value from jsonb_array_elements(
                   case when jsonb_typeof(b -> 'content') = 'array' then b -> 'content' else '[]' end)
                   with ordinality e order by e.ordinality loop
          case i ->> 'type'
            when 'text' then s := s || coalesce(i ->> 'text', '');
            when 'hardBreak' then s := s || ' ';
            when 'mention' then s := s || message_mention_text((i #>> '{attrs,id}')::uuid);
            else null;
          end case;
        end loop;
        v_out := array_append(v_out, s);
      when 'bulletList', 'orderedList' then
        for it in select e.value from jsonb_array_elements(
                    case when jsonb_typeof(b -> 'content') = 'array' then b -> 'content' else '[]' end)
                    with ordinality e order by e.ordinality loop
          v_in := message_body_lines(it -> 'content', '');
          for k in 1 .. coalesce(cardinality(v_in), 0) loop
            v_out := array_append(v_out,
              case when k = 1 then p_prefix || '- ' || v_in[k] else v_in[k] end);
          end loop;
        end loop;
      when 'blockquote' then
        v_out := v_out || message_body_lines(b -> 'content', p_prefix);
      when 'codeBlock' then
        s := coalesce(b #>> '{content,0,text}', '');
        v_out := v_out || case when s = '' then array[''] else string_to_array(s, E'\n') end;
      else null;
    end case;
  end loop;
  return v_out;
end $$;

create function message_body(p_content jsonb) returns text
language plpgsql stable security definer set search_path from current as $$
declare
  v_lines text[] := message_body_lines(p_content -> 'content', '');
begin
  while cardinality(v_lines) > 0 and btrim(v_lines[cardinality(v_lines)], E' \t\n\r') = '' loop
    v_lines := v_lines[1 : cardinality(v_lines) - 1];
  end loop;
  return array_to_string(v_lines, E'\n');
end $$;

revoke execute on function
  message_mention_text(uuid),
  message_body_lines(jsonb, text),
  message_body(jsonb),
  container_write_guard(uuid)
from public;

update message m set body = message_body(m.content)
where exists (select 1 from edge e
              where e.src = m.object_id and e.kind = 'mention'
                and not exists (select 1 from principal p where p.object_id = e.dst));
