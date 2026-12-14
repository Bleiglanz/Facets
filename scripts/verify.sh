#!/usr/bin/env bash
# Proves the build (implementation.md section 14, implementation3.md section 7). Stops at the first failure; prints
# VERIFY OK as its last line only if every step passed.
#
# Needs TEST_ADMIN_URL: a superuser connection to PostgreSQL 18 (scripts/dev-db.sh starts
# one; its default is used when the variable is unset). The last step asks the advisory
# databases of the two package registries and so needs the network.
set -euo pipefail
cd "$(dirname "$0")/.."

export TEST_ADMIN_URL="${TEST_ADMIN_URL:-postgres://postgres@127.0.0.1:5455/postgres}"
# Minimum line coverage of the Rust logic modules, in percent.
RUST_COVERAGE_MIN=85
step() { printf '\n==> %s\n' "$*"; }

# The two unit stages need no database, no network socket and no browser. Each prints its
# number of tests, its time and its line coverage, and fails below the coverage minimum
# (implementation3.md section 7).
step "1. unit-rust: cargo llvm-cov --lib"
if ! cargo llvm-cov --version >/dev/null 2>&1; then
  echo "cargo-llvm-cov is missing: cargo install cargo-llvm-cov && rustup component add llvm-tools-preview"
  exit 1
fi
cargo llvm-cov --lib --json --summary-only --output-path target/llvm-cov-summary.json
node scripts/coverage-rust.mjs target/llvm-cov-summary.json scripts/coverage-rust.txt "$RUST_COVERAGE_MIN"

step "2. unit-web: npm ci && npm run unit"
npm ci --no-audit --no-fund
npm run unit

step "3. cargo fmt --check"
cargo fmt --check

step "4. cargo clippy --all-targets -- -D warnings"
cargo clippy --all-targets -- -D warnings

step "5. npm run build"
npm run build

step "6. fresh database, facets migrate, sql/99_smoke.sql"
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

step "7. cargo test"
cargo test --no-fail-fast

step "8. npm run e2e"
if npx playwright --version >/dev/null 2>&1 && npx playwright install chromium >/dev/null 2>&1; then
  npm run e2e
else
  echo "E2E SKIPPED: Playwright Chromium could not be installed in this environment"
fi

step "9. container build"
if command -v docker >/dev/null 2>&1; then
  docker build -f deploy/Dockerfile -t facets:verify .
elif command -v podman >/dev/null 2>&1; then
  echo "docker not found; building with podman (Docker-compatible)"
  podman build -f deploy/Dockerfile -t facets:verify .
else
  echo "DOCKER SKIPPED"
fi

# Known vulnerabilities in what the build depends on (security review, decision D13).
# Both fail on a vulnerability; cargo audit only reports crates that are unmaintained.
step "10. dependency audits: cargo audit, npm audit"
if ! cargo audit --version >/dev/null 2>&1; then
  echo "cargo-audit is missing: cargo install cargo-audit --locked"
  exit 1
fi
cargo audit
npm audit

echo
echo "VERIFY OK"
