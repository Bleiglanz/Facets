#!/usr/bin/env bash
# Creates a fresh, empty Facets database <name> on the server of TEST_ADMIN_URL (a superuser
# connection): the roles of section 5 if they are missing, the database owned by
# facets_owner, the search_path settings and the facets schema. Prints two lines:
#   DATABASE_URL=...            (facets_app)
#   MIGRATE_DATABASE_URL=...    (facets_owner)
# Passwords: FACETS_OWNER_PASSWORD / FACETS_APP_PASSWORD (development defaults otherwise).
#   scripts/fresh-db.sh <name>          create (drops an existing database of that name)
#   scripts/fresh-db.sh --drop <name>   drop
set -euo pipefail

ADMIN="${TEST_ADMIN_URL:-postgres://postgres@127.0.0.1:5455/postgres}"
OWNER_PW="${FACETS_OWNER_PASSWORD:-facets_owner_dev}"
APP_PW="${FACETS_APP_PASSWORD:-facets_app_dev}"
export PGOPTIONS="-c client_min_messages=warning"
psql_admin() { psql "$ADMIN" -X -q -v ON_ERROR_STOP=1 "$@"; }

if [ "${1:-}" = "--drop" ]; then
  psql_admin -c "drop database if exists \"$2\" with (force)"
  exit 0
fi
NAME="${1:?usage: fresh-db.sh <name>}"
[[ "$NAME" =~ ^[a-z_][a-z0-9_]*$ ]] || { echo "invalid database name: $NAME" >&2; exit 1; }

{
psql_admin -v owner_pw="$OWNER_PW" -v app_pw="$APP_PW" <<'SQL'
select pg_advisory_lock(424242);
select exists (select 1 from pg_roles where rolname = 'app_user') as has_app_user \gset
\if :has_app_user
\else
  create role app_user nologin;
\endif
select exists (select 1 from pg_roles where rolname = 'facets_owner') as has_owner \gset
\if :has_owner
\else
  create role facets_owner login password :'owner_pw';
  create role facets_app login password :'app_pw' in role app_user;
  grant app_user to facets_owner;
\endif
-- The safety nets of deploy/init-db.sh, also for roles created before they existed.
alter role facets_app set idle_in_transaction_session_timeout = '15s';
alter role facets_app set lock_timeout = '5s';
alter role facets_app set statement_timeout = '10s';
select pg_advisory_unlock(424242);
SQL
} >/dev/null
psql_admin -c "drop database if exists $NAME with (force)"
psql_admin -c "create database $NAME owner facets_owner"
psql_admin -c "alter role facets_owner in database $NAME set search_path = facets"
psql_admin -c "alter role facets_app in database $NAME set search_path = facets"

# host:port of the admin URL, for the role URLs.
HOSTPORT=$(psql_admin -At -c "select coalesce(inet_server_addr()::text, '127.0.0.1') || ':' || current_setting('port')")
HOSTPORT=${HOSTPORT/\/32/}
OWNER_URL="postgres://facets_owner:$OWNER_PW@$HOSTPORT/$NAME"
psql "$OWNER_URL" -X -q -v ON_ERROR_STOP=1 -c "create schema facets authorization facets_owner"
if [ "$(psql "$OWNER_URL" -X -At -c "select current_setting('server_version_num')::int < 180000")" = "t" ]; then
  echo "WARNING: PostgreSQL is older than 18; installing scripts/pg-shim-uuidv7.sql" >&2
  psql "$OWNER_URL" -X -q -v ON_ERROR_STOP=1 -f "$(dirname "$0")/pg-shim-uuidv7.sql" >/dev/null
fi
echo "DATABASE_URL=postgres://facets_app:$APP_PW@$HOSTPORT/$NAME"
echo "MIGRATE_DATABASE_URL=$OWNER_URL"
