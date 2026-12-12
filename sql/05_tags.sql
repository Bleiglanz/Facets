-- Facets, part 4, item 3: tags.
--
-- A tag is a label that applies to anything: a document, a ticket, a table row, a message,
-- a file, a channel. It is an object of its own (facet "tag") that lives in a space and
-- follows that space's permissions. That an object carries a tag is an edge of kind 'tag'
-- from the object to the tag, without a source column.

set search_path = facets, public;

-- ---------------------------------------------------------------------------
-- The facet
-- ---------------------------------------------------------------------------

create table tag (
  object_id uuid primary key references object,
  name      text not null check (name = btrim(name) and name <> '' and length(name) <= 50
                                 and name !~ '[#[:cntrl:]]'),
  color     text not null default 'gray' check (color in
              ('gray', 'blue', 'green', 'amber', 'red', 'purple', 'pink', 'teal')),
  -- The space the tag lives in, kept here because a name is unique within it. A tag does
  -- not move (tag_stays below), so this never differs from the object's container.
  space     uuid not null references object,
  -- False while the tag is in the trash: its name is free for a new tag meanwhile.
  live      boolean not null default true
);
create unique index tag_name on tag (space, lower(name)) where live;

insert into facet_def (name, pg_table, is_system) values ('tag', 'tag', true);
insert into column_def (facet_id, name, pg_name, kind, role, is_system) values
  (facet('tag'), 'Name',  'name',  'text', 'title', true),
  (facet('tag'), 'Color', 'color', 'text', null,    true);

select facet_secure(facet('tag'));
-- Renaming and recolouring are direct updates; where a tag lives is not the caller's to say.
revoke update on tag from app_user;
grant update (name, color) on tag to app_user;

alter table edge drop constraint edge_kind_check;
alter table edge add constraint edge_kind_check
  check (kind in ('relation', 'mention', 'embed', 'derived', 'tag'));
alter table edge add constraint edge_tag_plain check (kind <> 'tag' or src_column is null);

-- A tag stays in its space, and follows its object into the trash and back.
create function tag_follows() returns trigger
language plpgsql security definer set search_path from current as $$
begin
  if new.facet_id <> facet('tag') then
    return new;
  end if;
  if new.container_id is distinct from old.container_id then
    raise exception 'a tag stays in its space';
  end if;
  if (new.deleted_at is null) <> (old.deleted_at is null) then
    if new.deleted_at is null and exists (
         select 1 from tag t join tag mine on mine.object_id = new.id
         where t.space = mine.space and lower(t.name) = lower(mine.name)
           and t.live and t.object_id <> new.id) then
      raise exception 'a tag with this name exists';
    end if;
    update tag set live = new.deleted_at is null where object_id = new.id;
  end if;
  return new;
end $$;
create trigger tag_follows before update of container_id, deleted_at on object
  for each row execute function tag_follows();

-- ---------------------------------------------------------------------------
-- Functions
-- ---------------------------------------------------------------------------

-- A new tag in a space; needs write on the space. A tag of that name (in any case) that
-- exists there already is returned instead, so "create on the fly" may be used by two
-- people at once.
create function tag_create(p_container uuid, p_name text, p_color text default 'gray') returns uuid
language plpgsql security definer set search_path from current as $$
declare
  v_id   uuid;
  v_name text := btrim(coalesce(p_name, ''));
begin
  if not exists (select 1 from object o
                 where o.id = p_container and o.facet_id = facet('space') and o.deleted_at is null) then
    raise exception 'tags live in spaces';
  end if;
  if not can(p_container, 4) then
    perform deny();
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

-- Replaces the tags of an object by p_tags, in the order given. Needs write on the object;
-- a message is tagged by its author. A new tag must be one the caller can read. A tag that
-- is there already and that the caller cannot read (or that lies in the trash) was not
-- offered to them and stays: the same rule as relation_set.
create function tags_set(p_obj uuid, p_tags uuid[]) returns void
language plpgsql security definer set search_path from current as $$
declare
  v_facet  int;
  v_acl    bigint;
  v_author uuid;
  v_tags   uuid[];
  v_old    uuid[];
begin
  select facet_id, acl_id, created_by into v_facet, v_acl, v_author
  from object where id = p_obj and deleted_at is null;
  if not found then
    perform deny();
  end if;
  if v_facet = facet('tag') then
    raise exception 'a tag carries no tags';
  end if;
  if v_facet = facet('message') then
    if not is_master() and (v_author is distinct from app_principal() or not has_right(v_acl, 2)) then
      perform deny();
    end if;
  elsif not can(p_obj, 4) then
    perform deny();
  end if;

  select coalesce(array_agg(dst order by position, dst), '{}') into v_old
  from edge where src = p_obj and kind = 'tag';

  -- Without duplicates, in the order given.
  select coalesce(array_agg(s.id order by s.ord), '{}') into v_tags
  from (select t.id, min(t.ord) as ord
        from unnest(coalesce(p_tags, '{}')) with ordinality t (id, ord) group by t.id) s;

  if exists (
       select 1 from unnest(v_tags) t (id)
       where not (t.id = any (v_old))
         and not exists (select 1 from object o
                         where o.id = t.id and o.facet_id = facet('tag')
                           and o.deleted_at is null and has_right(o.acl_id, 1))) then
    raise exception 'unknown tag';
  end if;

  select v_tags || coalesce(array_agg(e.dst order by e.position, e.dst), '{}') into v_tags
  from edge e join object o on o.id = e.dst
  where e.src = p_obj and e.kind = 'tag' and not (e.dst = any (v_tags))
    and (o.deleted_at is not null or not has_right(o.acl_id, 1));

  if v_old = v_tags then
    return;
  end if;

  delete from edge where src = p_obj and kind = 'tag';
  insert into edge (src, dst, kind, position)
  select p_obj, t.id, 'tag', t.ord from unnest(v_tags) with ordinality t (id, ord);

  insert into op (actor, object_id, kind, old, new)
  values (actor(), p_obj, 'set',
          jsonb_build_object('tags', to_jsonb(v_old)), jsonb_build_object('tags', to_jsonb(v_tags)));
  -- A message's "edited" belongs to its text; its place in "recently changed" does not move.
  if v_facet <> facet('message') then
    update object set updated_at = now(), updated_by = actor() where id = p_obj;
  end if;
end $$;
