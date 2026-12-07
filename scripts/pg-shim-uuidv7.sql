-- scripts/pg-shim-uuidv7.sql (tests on PostgreSQL < 18 only)
-- Never applied by `facets migrate` or in any deployment path.
create function uuidv7() returns uuid language sql volatile as $$
  select (lpad(to_hex((extract(epoch from clock_timestamp()) * 1000)::bigint), 12, '0')
          || '7' || substr(encode(uuid_send(gen_random_uuid()), 'hex'), 14))::uuid
$$;
