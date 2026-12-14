#!/usr/bin/env bash
# Starts PostgreSQL 18 for development and tests, creates the Facets roles and database
# (deploy/init-db.sh) if they are missing, and prints the environment to use.
#
# Uses a locally installed PostgreSQL 18 (a private cluster under .devdb/) when available,
# otherwise a postgres:18 container (docker or podman).
#   scripts/dev-db.sh          start
#   scripts/dev-db.sh stop     stop
#   scripts/dev-db.sh --reset  start, then drop the facets database and create it empty
#                              (there is no upgrade from an earlier schema: run
#                              `cargo run -- migrate` and `set-password system` afterwards)
set -euo pipefail
cd "$(dirname "$0")/.."

PORT="${FACETS_DEV_PG_PORT:-5455}"
OWNER_PW="${FACETS_OWNER_PASSWORD:-facets_owner_dev}"
APP_PW="${FACETS_APP_PASSWORD:-facets_app_dev}"
PGBIN="${PGBIN:-/usr/lib/postgresql/18/bin}"
DATA=".devdb/data"
CONTAINER=facets-dev-pg

engine() {
  if command -v docker >/dev/null 2>&1; then echo docker
  elif command -v podman >/dev/null 2>&1; then echo podman
  fi
}

if [ "${1:-}" = "stop" ]; then
  if [ -x "$PGBIN/pg_ctl" ] && [ -d "$DATA" ]; then
    "$PGBIN/pg_ctl" -D "$DATA" -m fast stop || true
  elif [ -n "$(engine)" ]; then
    "$(engine)" rm -f "$CONTAINER" >/dev/null || true
  fi
  exit 0
fi

if [ -x "$PGBIN/pg_ctl" ]; then
  mkdir -p .devdb
  if [ ! -d "$DATA" ]; then
    "$PGBIN/initdb" -D "$DATA" -U postgres --auth=trust -E UTF8 --locale=C.UTF-8 >/dev/null
  fi
  if ! "$PGBIN/pg_ctl" -D "$DATA" status >/dev/null 2>&1; then
    "$PGBIN/pg_ctl" -D "$DATA" -l .devdb/postgres.log -w \
      -o "-p $PORT -k $PWD/.devdb -c listen_addresses=127.0.0.1 -c max_connections=300" start >/dev/null
  fi
else
  E="$(engine)"
  if [ -z "$E" ]; then
    echo "Neither PostgreSQL 18 binaries ($PGBIN) nor docker/podman found." >&2
    exit 1
  fi
  if ! "$E" ps --format '{{.Names}}' | grep -qx "$CONTAINER"; then
    "$E" rm -f "$CONTAINER" >/dev/null 2>&1 || true
    "$E" run -d --name "$CONTAINER" -p "127.0.0.1:$PORT:5432" \
      -e POSTGRES_HOST_AUTH_METHOD=trust docker.io/library/postgres:18 -c max_connections=300 >/dev/null
  fi
fi

ADMIN_URL="postgres://postgres@127.0.0.1:$PORT/postgres"
for _ in $(seq 1 60); do
  psql "$ADMIN_URL" -tAc 'select 1' >/dev/null 2>&1 && break
  sleep 0.5
done

if [ "${1:-}" = "--reset" ] && psql "$ADMIN_URL" -tAc "select 1 from pg_roles where rolname = 'facets_owner'" | grep -q 1; then
  # The roles stay; the database, its settings and its schema are made anew.
  psql "$ADMIN_URL" -X -q -v ON_ERROR_STOP=1 >/dev/null <<'SQL'
drop database if exists facets with (force);
create database facets owner facets_owner;
alter role facets_owner in database facets set search_path = facets;
alter role facets_app   in database facets set search_path = facets;
\c facets facets_owner
create schema facets authorization facets_owner;
SQL
fi

if ! psql "$ADMIN_URL" -tAc "select 1 from pg_database where datname = 'facets'" | grep -q 1; then
  PGHOST=127.0.0.1 PGPORT="$PORT" POSTGRES_USER=postgres POSTGRES_DB=postgres \
    FACETS_OWNER_PASSWORD="$OWNER_PW" FACETS_APP_PASSWORD="$APP_PW" deploy/init-db.sh >/dev/null
fi

# The safety nets of deploy/init-db.sh, also for a cluster created before they existed.
psql "$ADMIN_URL" -X -q -c "alter role facets_app set idle_in_transaction_session_timeout = '15s'" \
  -c "alter role facets_app set lock_timeout = '5s'" \
  -c "alter role facets_app set statement_timeout = '10s'" >/dev/null

cat <<ENV
# PostgreSQL $(psql "$ADMIN_URL" -tAc 'show server_version') is running on 127.0.0.1:$PORT
export DATABASE_URL=postgres://facets_app:$APP_PW@127.0.0.1:$PORT/facets
export MIGRATE_DATABASE_URL=postgres://facets_owner:$OWNER_PW@127.0.0.1:$PORT/facets
export TEST_ADMIN_URL=$ADMIN_URL
export PUBLIC_URL=http://localhost:8080
ENV
