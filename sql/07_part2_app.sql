-- 07_part2_app.sql
-- Migration 6: what the application of part 2 needs beyond the model and its functions.
--   * the number of people who can read an object (the member count of a channel)
-- Run as the schema owner after 06_part2_functions.sql.

begin;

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

commit;
