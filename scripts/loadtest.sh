#!/usr/bin/env bash
# The load test of implementation4.md, item 2: a fresh database (facets_load) with the data
# set, a release build of the server, the steps and the fault run. Writes results.md into
# target/loadtest/ (the tables of docs/loadtest.md). Needs TEST_ADMIN_URL (a superuser
# connection, default: the development server of scripts/dev-db.sh) and a built front end.
#
#   scripts/loadtest.sh                       the full run: 100 to 2,000 users, about an hour and a half
#   LOAD_STEPS=50,100 LOAD_SECS=30 LOAD_USERS=100 scripts/loadtest.sh     a short trial
#   LOAD_KEEP=1 scripts/loadtest.sh           keep the database, and reuse a seeded one
#
# The load test reports; it never fails a build and is not part of scripts/verify.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

ADMIN="${TEST_ADMIN_URL:-postgres://postgres@127.0.0.1:5455/postgres}"
DB="${LOAD_DB:-facets_load}"
PORT="${LOAD_PORT:-8092}"
USERS="${LOAD_USERS:-2000}"
STEPS="${LOAD_STEPS:-100,250,500,1000,2000}"
SECS="${LOAD_SECS:-300}"
WARMUP="${LOAD_WARMUP:-30}"
FAULT_USERS="${LOAD_FAULT_USERS:-250}"
OUT="${LOAD_OUT:-target/loadtest}"
mkdir -p "$OUT"

# Thousands of open connections on both sides.
ulimit -n "$(ulimit -Hn)" 2>/dev/null || true
echo "open files allowed: $(ulimit -n)"

cargo build --release --quiet --bin facets
cargo build --release --quiet -p loadtest

APP_PW="${FACETS_APP_PASSWORD:-facets_app_dev}"
OWNER_PW="${FACETS_OWNER_PASSWORD:-facets_owner_dev}"
HOSTPORT="$(printf '%s' "$ADMIN" | sed -E 's#^[a-z]+://([^@/]*@)?([^/]+)/.*$#\2#')"
ADMIN_DB="$(printf '%s' "$ADMIN" | sed -E "s#/[^/]*\$#/$DB#")"
seeded() { psql "$ADMIN_DB" -X -Atc "select count(*) from facets.principal where name like 'load%'" 2>/dev/null || echo 0; }

if [ -n "${LOAD_KEEP:-}" ] && [ -f "$OUT/data.json" ] && [ "$(seeded)" -ge "$USERS" ]; then
  echo "reusing the seeded database $DB"
  export DATABASE_URL="postgres://facets_app:$APP_PW@$HOSTPORT/$DB"
  export MIGRATE_DATABASE_URL="postgres://facets_owner:$OWNER_PW@$HOSTPORT/$DB"
  # The server does not migrate; a seeded database may be older than the build.
  target/release/facets migrate
else
  while IFS= read -r line; do export "${line?}"; done < <(TEST_ADMIN_URL="$ADMIN" scripts/fresh-db.sh "$DB")
  target/release/facets migrate
  target/release/loadtest seed --db "$DATABASE_URL" --users "$USERS" --out "$OUT/data.json"
  psql "$ADMIN_DB" -X -q -c "analyze"
fi

export FILES_DIR="$OUT/files" RUST_LOG="${RUST_LOG:-warn}" LOG_FORMAT=text
export PUBLIC_URL="http://127.0.0.1:$PORT" BIND_ADDR="127.0.0.1:$PORT"
env -u MIGRATE_DATABASE_URL target/release/facets serve > "$OUT/server.log" 2>&1 &
SERVER=$!
cleanup() {
  kill "$SERVER" 2>/dev/null || true
  wait "$SERVER" 2>/dev/null || true
  [ -n "${LOAD_KEEP:-}" ] || TEST_ADMIN_URL="$ADMIN" scripts/fresh-db.sh --drop "$DB" >/dev/null 2>&1 || true
}
trap cleanup EXIT
for _ in $(seq 1 100); do
  curl -fsS "http://127.0.0.1:$PORT/healthz" >/dev/null 2>&1 && break
  sleep 0.2
done

target/release/loadtest run --url "http://127.0.0.1:$PORT" --data "$OUT/data.json" \
  --admin-db "$ADMIN_DB" --db-name "$DB" --pid "$SERVER" --out "$OUT" \
  --steps "$STEPS" --secs "$SECS" --warmup "$WARMUP" --fault-users "$FAULT_USERS" || true

echo "warnings and errors in the server log: $(grep -c -E 'WARN|ERROR' "$OUT/server.log" || true)"
echo "LOADTEST DONE: $OUT/results.md"
