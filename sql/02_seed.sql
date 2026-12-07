-- 02_seed.sql
-- Bootstrap data: principals, root spaces, the document workflow,
-- one starter document and two starter tables linked by a relation.
-- Run once after 01_core.sql, as the schema owner.

begin;

do $$
declare
  sys   uuid := system_principal();
  evr   uuid := everyone_principal();
  wf    int;
  a_dir bigint;
  dir   uuid := uuidv7();
  home  uuid;
  admin uuid;
  doc   uuid;
  companies uuid;
  contacts  uuid;
  acme   uuid;
  globex uuid;
begin
  -- Document workflow: draft -> review -> approved, with the way back.
  insert into workflow (name) values ('document review') returning id into wf;
  insert into workflow_state (workflow_id, id, name, category, is_initial) values
    (wf, 1, 'draft',    'open',   true),
    (wf, 2, 'review',   'active', false),
    (wf, 3, 'approved', 'done',   false);
  insert into workflow_transition (workflow_id, from_state, to_state) values
    (wf, 1, 2), (wf, 2, 3), (wf, 2, 1), (wf, 3, 1);
  update facet_def set workflow_id = wf where name = 'document';

  -- Bootstrap by hand: the directory space, the system principal and the everyone group
  -- reference each other, so created_by is checked at the end of this block.
  set constraints object_created_by_fkey deferred;

  insert into acl default values returning id into a_dir;
  insert into object (id, facet_id, acl_id, created_by)
    values (dir, facet('space'), a_dir, sys);
  insert into space (object_id, name) values (dir, 'Directory');
  update acl set owner_object = dir where id = a_dir;

  insert into object (id, facet_id, container_id, acl_id, created_by) values
    (sys, facet('principal'), dir, a_dir, sys),
    (evr, facet('principal'), dir, a_dir, sys);
  insert into principal (object_id, kind, name) values
    (sys, 'service', 'system'),
    (evr, 'group',   'everyone');
  insert into acl_entry (acl_id, principal_id, rights) values
    (a_dir, sys, 15),
    (a_dir, evr, 1);
  insert into core_ref (name, object_id) values ('directory', dir);

  set constraints object_created_by_fkey immediate;

  -- From here on everything goes through the public functions, as the system principal.
  perform set_config('app.principal', sys::text, true);

  admin := principal_create('user', 'admin');

  home := space_create('Home');
  insert into core_ref (name, object_id) values ('home', home);
  perform acl_grant(home, evr, 7);      -- everyone: read, comment, write
  perform acl_grant(home, admin, 15);   -- admin: everything

  -- Starter document
  doc := document_create(home, 'Welcome',
    'This is the first document. It starts in the draft state of the document workflow.');

  -- Starter tables
  companies := datatable_create(home, 'Companies');
  perform datatable_add_column(companies, 'Name', 'text');
  perform datatable_add_column(companies, 'Founded', 'integer');

  contacts := datatable_create(home, 'Contacts');
  perform datatable_add_column(contacts, 'Name', 'text');
  perform datatable_add_column(contacts, 'Email', 'text');
  perform datatable_add_column(contacts, 'Company', 'relation', companies);
  perform datatable_add_column(contacts, 'Notes', 'richtext');

  acme   := row_create(companies, '{"Name": "Acme GmbH", "Founded": 1999}');
  globex := row_create(companies, '{"Name": "Globex AG", "Founded": 2011}');

  perform row_create(contacts, jsonb_build_object(
    'Name', 'Ada Example', 'Email', 'ada@example.com', 'Company', acme,
    'Notes', 'Met at the trade fair.'));
  perform row_create(contacts, jsonb_build_object(
    'Name', 'Ben Example', 'Email', 'ben@example.com', 'Company', globex));
end $$;

commit;
