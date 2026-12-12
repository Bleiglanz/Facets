-- Facets: search (implementation4.md, item 1).
--
-- Titles are found by trigrams (part of a word, a typo, while typing); text is found by
-- full-text search in German and English at once, because content is mixed. Run as the
-- schema owner, after 03_seed.sql.

set search_path = facets;

-- A trusted extension: the owner of the database may create it. Where the environment
-- refuses, deploy/init-db.sh creates it as a superuser and this line finds it there.
create extension if not exists pg_trgm;

-- ---------------------------------------------------------------------------
-- Titles: one index for every facet
-- ---------------------------------------------------------------------------

create index object_title_trgm on object using gin (title gin_trgm_ops);

-- ---------------------------------------------------------------------------
-- Text: the German and the English analysis, stored with the row
-- ---------------------------------------------------------------------------
-- Queries match with
--   fts @@ (websearch_to_tsquery('german', $1) || websearch_to_tsquery('english', $1))
-- The columns are stored (PostgreSQL 18 makes generated columns virtual unless told
-- otherwise, and a virtual column cannot be indexed).

alter table document add column fts tsvector generated always as (
  setweight(to_tsvector('german'::regconfig, title), 'A') ||
  setweight(to_tsvector('english'::regconfig, title), 'A') ||
  setweight(to_tsvector('german'::regconfig, body), 'B') ||
  setweight(to_tsvector('english'::regconfig, body), 'B')
) stored;

alter table ticket add column fts tsvector generated always as (
  setweight(to_tsvector('german'::regconfig, title), 'A') ||
  setweight(to_tsvector('english'::regconfig, title), 'A') ||
  setweight(to_tsvector('german'::regconfig, description), 'B') ||
  setweight(to_tsvector('english'::regconfig, description), 'B')
) stored;

-- On the partitioned parent: every partition, present and future, gets the column and
-- its index.
alter table message add column fts tsvector generated always as (
  to_tsvector('german'::regconfig, body) || to_tsvector('english'::regconfig, body)
) stored;

drop index document_fts;
drop index ticket_fts;
drop index message_fts;

create index document_fts on document using gin (fts);
create index ticket_fts on ticket using gin (fts);
create index message_fts on message using gin (fts);

-- ---------------------------------------------------------------------------
-- Candidates
-- ---------------------------------------------------------------------------
-- Why these are functions of the owner and not queries of the application: neither
-- "ilike", "<%" nor "@@" is leakproof, so under row level security PostgreSQL must test
-- the policy on every row before it may look at the title or the text, and the indexes
-- above are never used. Here the index finds the rows first and the rule of the
-- object_select policy is applied to them, word for word. The functions return ids and a
-- rank only; the application reads everything it shows through row level security.

-- Titles that contain the input and, when those are fewer than asked for and the input
-- has three characters or more, titles that hold a word close to it (one wrong letter in
-- a word of seven; the threshold is that of pg_trgm, 0.6). Shorter inputs match the start
-- of a title only.
-- The score: 4 the title itself, 3 its start, 2 a part of it, each plus the share of the
-- title that the input covers (short titles first); 1 plus the word similarity for a
-- close word. Similarity is computed for close words only: it is the costly part, and an
-- input that many titles contain needs none of it.
create function search_titles(p_q text, p_facets text[], p_limit int)
returns table (id uuid, score real)
language sql stable security definer set search_path from current as $$
  with q as (
    select replace(replace(replace(p_q, '\', '\\'), '%', '\%'), '_', '\_') as esc,
           char_length(p_q) < 3 as short
  ),
  part as (
    select o.id, o.title,
           (case when lower(o.title) = lower(p_q) then 4
                 when o.title ilike q.esc || '%' then 3
                 else 2 end
            + least(char_length(p_q)::real / greatest(char_length(o.title), 1), 1) * 0.99)::real as score
    from q, object o
    where o.deleted_at is null
      and p_q <> ''
      and o.facet_id in (select f.id from facet_def f where f.name = any (p_facets))
      and o.title ilike case when q.short then q.esc || '%' else '%' || q.esc || '%' end
      and ((select is_master()) or o.acl_id = any ((select acls_with(1))::bigint[]))
    order by 3 desc, lower(o.title), o.id
    limit p_limit
  ),
  close as (
    select o.id, o.title, (1 + word_similarity(p_q, o.title) * 0.99)::real as score
    from q, object o
    where not q.short
      and (select count(*) from part) < p_limit
      and o.deleted_at is null
      and o.facet_id in (select f.id from facet_def f where f.name = any (p_facets))
      and p_q <% o.title
      and o.id not in (select p.id from part p)
      and ((select is_master()) or o.acl_id = any ((select acls_with(1))::bigint[]))
    order by 3 desc, lower(o.title), o.id
    limit p_limit
  )
  select f.id, f.score
  from (select * from part union all select * from close) f
  order by f.score desc, lower(f.title), f.id
  limit p_limit
$$;

-- The German and the English reading of an input, either of which may match.
create function search_query(p_q text) returns tsquery
language sql stable set search_path from current as $$
  select websearch_to_tsquery('german', p_q) || websearch_to_tsquery('english', p_q)
$$;

-- Documents, tickets and messages whose text matches, best first. Of an input that
-- matches very much, the first 2,000 readable matches of each kind are ranked.
create function search_text(p_q text, p_facets text[], p_limit int)
returns table (id uuid, rank real)
language sql stable security definer set search_path from current as $$
  with q as (select search_query(p_q) as tsq),
  found as (
    (select d.object_id as id, d.fts
     from q, document d join object o on o.id = d.object_id
     where 'document' = any (p_facets) and d.fts @@ q.tsq and o.deleted_at is null
       and ((select is_master()) or o.acl_id = any ((select acls_with(1))::bigint[]))
     limit 2000)
    union all
    (select k.object_id, k.fts
     from q, ticket k join object o on o.id = k.object_id
     where 'ticket' = any (p_facets) and k.fts @@ q.tsq and o.deleted_at is null
       and ((select is_master()) or o.acl_id = any ((select acls_with(1))::bigint[]))
     limit 2000)
    union all
    (select m.object_id, m.fts
     from q, message m join object o on o.id = m.object_id
     where 'message' = any (p_facets) and m.fts @@ q.tsq and o.deleted_at is null
       and ((select is_master()) or o.acl_id = any ((select acls_with(1))::bigint[]))
     limit 2000)
  )
  select f.id, ts_rank_cd(f.fts, q.tsq)::real
  from found f, q
  order by 2 desc, f.id desc
  limit p_limit
$$;
