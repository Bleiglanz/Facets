-- Facets, part 4, item 4: templates.
--
-- object_copy makes a deep copy of a document, a table or a whole space; it is also
-- "Duplicate". A template is an object of facet "template" in the root space "Templates";
-- the blueprint it copies from lies inside the template object, so it follows the
-- template's permissions and goes to the trash with it.

set search_path = facets, public;

-- ---------------------------------------------------------------------------
-- The configuration of a copied view: column ids, option ids and row ids are replaced by
-- those of the copy. The shape is the one the application stores (viewspec::to_json):
--   {filters: [{column, op, value, value2, label}], sorts: [{column, dir}],
--    columns: [id], group_by: key, date: id, chart: {type, x, y: {agg, column}, series}}
-- A key is a column id (a number) or the name of a pseudo-column; only ids are mapped.
-- p_cols, p_choices and p_objs map old ids (as text keys) to new ones; p_choice_cols has
-- the old ids of the choice columns as keys.
-- ---------------------------------------------------------------------------

create function copy_key(p_key jsonb, p_cols jsonb) returns jsonb
language sql immutable as $$
  select case
    when jsonb_typeof(p_key) in ('number', 'string') and p_cols ? (p_key #>> '{}')
      then p_cols -> (p_key #>> '{}')
    else p_key
  end
$$;

create function copy_view_config(
  p_config jsonb, p_cols jsonb, p_choices jsonb, p_choice_cols jsonb, p_objs jsonb
) returns jsonb
language plpgsql immutable as $$
declare
  c jsonb := p_config;
  f jsonb;
  v jsonb;
  out jsonb;
begin
  if jsonb_typeof(c -> 'filters') = 'array' then
    out := '[]';
    for f in select * from jsonb_array_elements(c -> 'filters') loop
      if jsonb_typeof(f) = 'object' then
        v := f -> 'value';
        if p_choice_cols ? (f -> 'column' #>> '{}') and p_choices ? (v #>> '{}') then
          -- The option of a copied select column.
          f := jsonb_set(f, '{value}', p_choices -> (v #>> '{}'));
        elsif jsonb_typeof(v) = 'array' then
          -- Rows named by a relation filter: those that were copied too.
          f := jsonb_set(f, '{value}', (
            select coalesce(jsonb_agg(coalesce(p_objs -> (e #>> '{}'), e) order by ord), '[]')
            from jsonb_array_elements(v) with ordinality x (e, ord)));
        end if;
        if f ? 'column' then
          f := jsonb_set(f, '{column}', copy_key(f -> 'column', p_cols));
        end if;
      end if;
      out := out || jsonb_build_array(f);
    end loop;
    c := jsonb_set(c, '{filters}', out);
  end if;
  if jsonb_typeof(c -> 'sorts') = 'array' then
    c := jsonb_set(c, '{sorts}', (
      select coalesce(jsonb_agg(
               case when jsonb_typeof(s) = 'object' and s ? 'column'
                    then jsonb_set(s, '{column}', copy_key(s -> 'column', p_cols)) else s end
               order by ord), '[]')
      from jsonb_array_elements(c -> 'sorts') with ordinality x (s, ord)));
  end if;
  if jsonb_typeof(c -> 'columns') = 'array' then
    c := jsonb_set(c, '{columns}', (
      select coalesce(jsonb_agg(copy_key(k, p_cols) order by ord), '[]')
      from jsonb_array_elements(c -> 'columns') with ordinality x (k, ord)));
  end if;
  if c ? 'group_by' then
    c := jsonb_set(c, '{group_by}', copy_key(c -> 'group_by', p_cols));
  end if;
  if c ? 'date' then
    c := jsonb_set(c, '{date}', copy_key(c -> 'date', p_cols));
  end if;
  if jsonb_typeof(c -> 'chart') = 'object' then
    if c -> 'chart' ? 'x' then
      c := jsonb_set(c, '{chart,x}', copy_key(c #> '{chart,x}', p_cols));
    end if;
    if c -> 'chart' ? 'series' then
      c := jsonb_set(c, '{chart,series}', copy_key(c #> '{chart,series}', p_cols));
    end if;
    if jsonb_typeof(c #> '{chart,y}') = 'object' and c #> '{chart,y}' ? 'column' then
      c := jsonb_set(c, '{chart,y,column}', copy_key(c #> '{chart,y,column}', p_cols));
    end if;
  end if;
  return c;
end $$;

-- ---------------------------------------------------------------------------
-- object_copy
-- ---------------------------------------------------------------------------

-- A deep copy of a document, a table or a space into p_container. Returns the new object.
--
--   Document  title and text with a fork of the rich-text state; the pages below it.
--   Table     its columns (new ids), options, title column and saved views, with the ids
--             in their configuration replaced; its rows only with p_with_rows.
--   Space     the space and, recursively, its spaces, documents, tables, channels
--             (without messages) and views. Tickets, files and tags are not copied.
--
-- Needs read on the source and write on the container. What the caller cannot read is
-- left out, with everything below it. Every copy starts in the initial state of its
-- workflow and inherits its permissions from the new container. Relations between copied
-- rows point to the copies; relations to rows outside are kept where the caller can read
-- the target. A relation column to a copied table points to the copy of that table.
-- p_title names the copy; without it the copy has the title of its source.
create function object_copy(
  p_src uuid, p_container uuid, p_with_rows boolean default false, p_title text default null
) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  s          record;
  n          record;
  c          record;
  ch         record;
  t          record;
  v_acl      bigint;
  v_nodes    jsonb;
  v_objs     jsonb := '{}';      -- old object id -> new object id
  v_facets   jsonb := '{}';      -- old row facet -> new row facet
  v_cols     jsonb := '{}';      -- old column id -> new column id
  v_choices  jsonb := '{}';      -- old option id -> new option id
  v_choice_cols jsonb := '{}';   -- the old ids of choice columns
  v_rows     jsonb;
  v_parent   uuid;
  v_new      uuid;
  v_facet    int;
  v_col      int;
  v_id       int;
  v_title    text;
  v_names    text;
  v_exprs    text;
begin
  select o.acl_id, f.name as facet into s
  from object o join facet_def f on f.id = o.facet_id
  where o.id = p_src and o.deleted_at is null;
  if not found or not has_right(s.acl_id, 1) then
    perform deny();
  end if;
  if s.facet not in ('document', 'datatable', 'space') then
    raise exception 'documents, tables and spaces can be copied';
  end if;
  if exists (select 1 from core_ref r where r.object_id = p_src and r.name <> 'home') then
    raise exception 'this space belongs to the workspace and cannot be copied';
  end if;
  select acl_id into v_acl from object where id = p_container and deleted_at is null;
  if not found or not has_right(v_acl, 4) then
    perform deny();
  end if;

  -- 1. What is copied, read before anything is created: the source and what the caller
  --    can read below it, parents first.
  with recursive sub as (
    select o.id, o.container_id, 0 as depth from object o where o.id = p_src
    union all
    select o.id, o.container_id, sub.depth + 1
    from object o
    join sub on o.container_id = sub.id
    join facet_def f on f.id = o.facet_id
    where o.deleted_at is null and has_right(o.acl_id, 1)
      and f.name in ('space', 'document', 'datatable', 'channel', 'view')
      and not exists (select 1 from channel d where d.object_id = o.id and d.is_direct)
      and sub.depth < 64
  )
  select jsonb_agg(jsonb_build_object('id', sub.id, 'container', sub.container_id,
                                      'facet', f.name, 'depth', sub.depth)
                   order by sub.depth, o.position, o.id) into v_nodes
  from sub join object o on o.id = sub.id join facet_def f on f.id = o.facet_id;

  -- 2. Spaces, documents, channels and tables.
  for n in select * from jsonb_to_recordset(v_nodes)
             as x (id uuid, container uuid, facet text, depth int) loop
    continue when n.facet = 'view';
    v_parent := case when n.depth = 0 then p_container else (v_objs ->> n.container::text)::uuid end;
    continue when v_parent is null;
    v_title := case when n.depth = 0 then nullif(btrim(p_title), '') end;
    if n.facet = 'space' then
      select space_create(coalesce(v_title, sp.name), v_parent) into v_new
      from space sp where sp.object_id = n.id;
    elsif n.facet = 'document' then
      select document_create(v_parent, coalesce(v_title, d.title), d.body) into v_new
      from document d where d.object_id = n.id;
      insert into richtext_state (object_id, column_id, state)
      select v_new, rs.column_id, rs.state from richtext_state rs where rs.object_id = n.id;
    elsif n.facet = 'channel' then
      -- A channel lives in a space; its messages stay where they are.
      continue when not exists (select 1 from object o where o.id = v_parent and o.facet_id = facet('space'));
      select channel_create(v_parent, cn.name) into v_new from channel cn where cn.object_id = n.id;
      update channel set topic = (select cn.topic from channel cn where cn.object_id = n.id)
      where object_id = v_new;
    else
      select datatable_create(v_parent, coalesce(v_title, d.name)), d.row_facet into v_new, v_facet
      from datatable d where d.object_id = n.id;
      v_facets := v_facets || jsonb_build_object(
        v_facet::text, (select row_facet from datatable where object_id = v_new));
    end if;
    v_objs := v_objs || jsonb_build_object(n.id::text, v_new);
    if n.depth > 0 then
      update object set position = (select o.position from object o where o.id = n.id)
      where id = v_new;
    end if;
  end loop;

  -- 3. Columns and options, once every table exists: a relation to a copied table leads
  --    to its copy.
  for c in select cd.* from column_def cd
           where v_facets ? cd.facet_id::text and cd.dropped_at is null
           order by cd.id loop
    v_col := facet_add_column(
      (v_facets ->> c.facet_id::text)::int, c.name, c.kind,
      case when c.kind = 'relation'
           then coalesce((v_facets ->> c.target_facet::text)::int, c.target_facet) end,
      c.role, c.multi);
    v_cols := v_cols || jsonb_build_object(c.id::text, v_col);
    if c.kind = 'choice' then
      v_choice_cols := v_choice_cols || jsonb_build_object(c.id::text, true);
      for ch in select * from column_choice where column_id = c.id order by position, id loop
        v_id := choice_add(v_col, ch.label, ch.color);
        v_choices := v_choices || jsonb_build_object(ch.id::text, v_id);
      end loop;
    end if;
  end loop;

  -- 4. Rows, when asked for: the ones the caller can read, in their order.
  if p_with_rows then
    for t in select d.object_id as old_table, d.row_facet as old_facet, f.pg_table as old_t,
                    (v_objs ->> d.object_id::text)::uuid as new_table,
                    (v_facets ->> d.row_facet::text)::int as new_facet,
                    (select nf.pg_table from facet_def nf
                     where nf.id = (v_facets ->> d.row_facet::text)::int) as new_t
             from datatable d join facet_def f on f.id = d.row_facet
             where v_objs ? d.object_id::text loop
      select coalesce(jsonb_object_agg(x.id::text, x.new), '{}') into v_rows
      from (select o.id, object_create(t.new_facet, t.new_table) as new
            from (select o.id from object o
                  where o.container_id = t.old_table and o.facet_id = t.old_facet
                    and o.deleted_at is null and has_right(o.acl_id, 1)
                  order by o.position, o.id) o) x;
      select coalesce(string_agg(format(', %I', nc.pg_name), '' order by oc.id), ''),
             coalesce(string_agg(
               case when oc.kind = 'choice' then format(', ($2 ->> r.%I::text)::int', oc.pg_name)
                    else format(', r.%I', oc.pg_name) end, '' order by oc.id), '')
        into v_names, v_exprs
      from column_def oc join column_def nc on nc.id = (v_cols ->> oc.id::text)::int
      where oc.facet_id = t.old_facet and oc.dropped_at is null
        and oc.kind not in ('relation', 'file');
      execute format(
        'insert into %I (object_id%s) select ($1 ->> r.object_id::text)::uuid%s
         from %I r where $1 ? r.object_id::text',
        t.new_t, v_names, v_exprs, t.old_t) using v_rows, v_choices;
      update object nw set position = o.position
      from object o
      where o.container_id = t.old_table and o.facet_id = t.old_facet
        and v_rows ? o.id::text and nw.id = (v_rows ->> o.id::text)::uuid;
      insert into richtext_state (object_id, column_id, state)
      select (v_rows ->> rs.object_id::text)::uuid, (v_cols ->> rs.column_id::text)::int, rs.state
      from richtext_state rs
      where v_rows ? rs.object_id::text and v_cols ? rs.column_id::text;
      v_objs := v_objs || v_rows;
    end loop;

    -- The relations of the copied rows. A target that was copied is replaced by its copy;
    -- another one is kept if the caller can read it. Files are not copied, so file cells
    -- start empty.
    insert into edge (src, dst, kind, src_column, position)
    select (v_objs ->> e.src::text)::uuid, coalesce((v_objs ->> e.dst::text)::uuid, e.dst),
           'relation', (v_cols ->> e.src_column::text)::int, e.position
    from edge e
    join column_def cd on cd.id = e.src_column and cd.kind = 'relation'
    join object tg on tg.id = e.dst
    where e.kind = 'relation' and v_cols ? e.src_column::text and v_objs ? e.src::text
      and tg.deleted_at is null
      and (v_objs ? e.dst::text or has_right(tg.acl_id, 1));
  end if;

  -- 5. What the copied texts mention and embed: the same objects as the source, as far
  --    as the caller can read them. (The text itself is copied as it is.)
  insert into edge (src, dst, kind, src_column, position)
  select (v_objs ->> e.src::text)::uuid, e.dst, e.kind,
         coalesce((v_cols ->> e.src_column::text)::int, e.src_column), e.position
  from edge e join object tg on tg.id = e.dst
  where e.kind in ('mention', 'embed') and v_objs ? e.src::text
    and tg.deleted_at is null and has_right(tg.acl_id, 1)
  on conflict do nothing;

  -- 6. Views, last: their configuration names columns, options and rows of the copy.
  for n in select * from jsonb_to_recordset(v_nodes)
             as x (id uuid, container uuid, facet text, depth int) loop
    continue when n.facet <> 'view';
    v_parent := (v_objs ->> n.container::text)::uuid;
    continue when v_parent is null;
    select sv.name, sv.renderer, sv.config,
           coalesce((v_objs ->> sv.source::text)::uuid, sv.source) as source,
           coalesce((v_facets ->> sv.source_facet::text)::int, sv.source_facet) as source_facet
      into c
    from saved_view sv where sv.object_id = n.id;
    -- A view of something outside the copy that the caller cannot read is left out.
    continue when not exists (select 1 from object o
                              where o.id = c.source and o.deleted_at is null
                                and has_right(o.acl_id, 1));
    v_new := view_create(v_parent, c.name, c.source, c.source_facet, c.renderer,
                         copy_view_config(c.config, v_cols, v_choices, v_choice_cols, v_objs));
    update object set position = (select o.position from object o where o.id = n.id)
    where id = v_new;
    v_objs := v_objs || jsonb_build_object(n.id::text, v_new);
  end loop;

  return (v_objs ->> p_src::text)::uuid;
end $$;

-- ---------------------------------------------------------------------------
-- Templates
-- ---------------------------------------------------------------------------

create table template (
  object_id   uuid primary key references object,
  name        text not null check (name = btrim(name) and name <> '' and length(name) <= 200),
  description text not null default '' check (length(description) <= 2000),
  kind        text not null check (kind in ('document', 'datatable', 'space')),
  -- The blueprint: an object of that kind inside the template object. Null only while
  -- the template is being made.
  source      uuid references object,
  -- The key of a template that ships with the application; installing is idempotent by it.
  builtin     text unique
);

insert into facet_def (name, pg_table, is_system) values ('template', 'template', true);
insert into column_def (facet_id, name, pg_name, kind, role, is_system) values
  (facet('template'), 'Name',        'name',        'text', 'title', true),
  (facet('template'), 'Description', 'description', 'text', null,    true);

select facet_secure(facet('template'));
-- Name and description are edited directly; what a template is made of is not.
revoke update on template from app_user;
grant update (name, description) on template to app_user;

-- The root space of the templates: everyone reads it, only the master writes it. It is
-- no place to navigate to (the application hides it like the directory).
do $$
declare
  v_space uuid;
begin
  perform set_config('app.principal', system_principal()::text, true);
  v_space := space_create('Templates');
  insert into core_ref (name, object_id) values ('templates', v_space);
  perform acl_grant(v_space, everyone_principal(), 1);
  perform set_config('app.principal', '', true);
end $$;

-- Is the object a template, a blueprint, or part of one?
create function in_templates(p_obj uuid) returns boolean
language sql stable security definer set search_path from current as $$
  select object_within(p_obj, (select object_id from core_ref where name = 'templates'))
$$;

-- A new template without its blueprint. It gets permissions of its own: everyone reads
-- it (from the templates space), its creator writes it, and so may rename it, edit its
-- blueprint and delete it. A built-in key is for the master.
create function template_create(
  p_kind text, p_name text, p_description text default '', p_builtin text default null
) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_space uuid;
  v_old   bigint;
  v_acl   bigint;
  v_id    uuid;
begin
  if app_principal() is null or (p_builtin is not null and not is_master()) then
    perform deny();
  end if;
  select r.object_id, o.acl_id into strict v_space, v_old
  from core_ref r join object o on o.id = r.object_id where r.name = 'templates';
  -- Without the right check: nobody but the master writes in the templates space.
  v_id := object_create(facet('template'), v_space, null, 0);
  insert into template (object_id, name, description, kind, builtin)
  values (v_id, btrim(coalesce(p_name, '')), coalesce(p_description, ''), p_kind, p_builtin);
  insert into acl (parent_id, owner_object) values (v_old, v_id) returning id into v_acl;
  perform acl_rematerialize(v_id, v_old, v_acl);
  insert into acl_entry (acl_id, principal_id, rights) values (v_acl, actor(), 7);
  return v_id;
end $$;

-- Names the blueprint of a template that has none yet: an object of the template's kind
-- that lies directly inside it. Needs write on the template.
create function template_attach(p_template uuid, p_source uuid) returns void
language plpgsql security definer set search_path from current as $$
declare
  t template;
begin
  select tp.* into t
  from template tp join object o on o.id = tp.object_id
  where tp.object_id = p_template and o.deleted_at is null
  for update of tp;
  if not found or not can(p_template, 4) then
    perform deny();
  end if;
  if t.source is not null then
    raise exception 'this template has its blueprint already';
  end if;
  if not exists (select 1 from object o join facet_def f on f.id = o.facet_id
                 where o.id = p_source and o.container_id = p_template
                   and o.deleted_at is null and f.name = t.kind) then
    raise exception 'the blueprint is an object of the template''s kind inside the template';
  end if;
  update template set source = p_source where object_id = p_template;
end $$;

-- Saves a document, a table or a space as a template: a copy of it (a table without its
-- rows) becomes the blueprint. Needs write on the source.
create function template_save(p_src uuid, p_name text, p_description text default '') returns uuid
language plpgsql security definer set search_path from current as $$
declare
  s     record;
  v_id  uuid;
  v_new uuid;
begin
  select o.acl_id, f.name as facet into s
  from object o join facet_def f on f.id = o.facet_id
  where o.id = p_src and o.deleted_at is null;
  if not found or not has_right(s.acl_id, 4) then
    perform deny();
  end if;
  if s.facet not in ('document', 'datatable', 'space') then
    raise exception 'documents, tables and spaces can be saved as templates';
  end if;
  v_id := template_create(s.facet, p_name, p_description);
  v_new := object_copy(p_src, v_id, false);
  perform template_attach(v_id, v_new);
  return v_id;
end $$;

-- Uses a template: a copy of its blueprint in p_container. Needs read on the template
-- and write on the container.
create function template_use(p_template uuid, p_container uuid, p_title text default null) returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_source uuid;
begin
  select tp.source into v_source
  from template tp join object o on o.id = tp.object_id
  where tp.object_id = p_template and o.deleted_at is null and has_right(o.acl_id, 1);
  if not found then
    perform deny();
  end if;
  if v_source is null then
    raise exception 'this template is empty';
  end if;
  return object_copy(v_source, p_container, false, p_title);
end $$;
