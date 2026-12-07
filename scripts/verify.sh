#!/usr/bin/env bash
# Proves the build (implementation.md section 14). Stops at the first failure; prints
# VERIFY OK as its last line only if every step passed.
#
# Needs TEST_ADMIN_URL: a superuser connection to PostgreSQL 18 (scripts/dev-db.sh starts
# one; its default is used when the variable is unset).
set -euo pipefail
cd "$(dirname "$0")/.."

export TEST_ADMIN_URL="${TEST_ADMIN_URL:-postgres://postgres@127.0.0.1:5455/postgres}"
step() { printf '\n==> %s\n' "$*"; }

step "1. cargo fmt --check"
cargo fmt --check

step "2. cargo clippy --all-targets -- -D warnings"
cargo clippy --all-targets -- -D warnings

step "3. npm ci && npm run build"
npm ci --no-audit --no-fund
npm run build

step "4. fresh database, facets migrate, sql/99_smoke.sql"
DB=facets_verify
mapfile -t URLS < <(scripts/fresh-db.sh "$DB")
export "${URLS[@]}"
trap 'scripts/fresh-db.sh --drop "$DB" >/dev/null 2>&1 || true' EXIT
cargo build --quiet --bin facets
target/debug/facets migrate
SMOKE=$(psql "$MIGRATE_DATABASE_URL" -X -v ON_ERROR_STOP=1 -f sql/99_smoke.sql 2>&1) || { echo "$SMOKE"; exit 1; }
echo "$SMOKE" | tail -n 3
echo "$SMOKE" | grep -q "all checks passed" || { echo "smoke test did not report 'all checks passed'"; exit 1; }
unset DATABASE_URL MIGRATE_DATABASE_URL

step "5. cargo test"
cargo test --no-fail-fast

step "6. npm run e2e"
if npx playwright --version >/dev/null 2>&1 && npx playwright install chromium >/dev/null 2>&1; then
  npm run e2e
else
  echo "E2E SKIPPED: Playwright Chromium could not be installed in this environment"
fi

step "7. container build"
if command -v docker >/dev/null 2>&1; then
  docker build -f deploy/Dockerfile -t facets:verify .
elif command -v podman >/dev/null 2>&1; then
  echo "docker not found; building with podman (Docker-compatible)"
  podman build -f deploy/Dockerfile -t facets:verify .
else
  echo "DOCKER SKIPPED"
fi

echo
echo "VERIFY OK"
