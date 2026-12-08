#!/bin/sh
# Creates the roles, the database and the schema for Facets. Run once as a superuser.
# Used by the Compose file through docker-entrypoint-initdb.d, and by scripts/dev-db.sh.
# Needs FACETS_OWNER_PASSWORD and FACETS_APP_PASSWORD in the environment.
set -eu
: "${FACETS_OWNER_PASSWORD:?FACETS_OWNER_PASSWORD is not set}"
: "${FACETS_APP_PASSWORD:?FACETS_APP_PASSWORD is not set}"

psql -v ON_ERROR_STOP=1 --no-psqlrc \
  --username "${POSTGRES_USER:-postgres}" --dbname "${POSTGRES_DB:-postgres}" \
  -v owner_pw="$FACETS_OWNER_PASSWORD" -v app_pw="$FACETS_APP_PASSWORD" <<'SQL'
create role app_user nologin;
create role facets_owner login password :'owner_pw';
create role facets_app   login password :'app_pw' in role app_user;
grant app_user to facets_owner;                 -- needed by sql/99_smoke.sql
create database facets owner facets_owner;
alter role facets_owner in database facets set search_path = facets;
alter role facets_app   in database facets set search_path = facets;
-- Safety nets: a transaction left open by mistake is ended, and a lock wait gives up, so
-- neither can hold up other requests for long.
alter role facets_app set idle_in_transaction_session_timeout = '15s';
alter role facets_app set lock_timeout = '5s';
\c facets facets_owner
create schema facets authorization facets_owner;
SQL
