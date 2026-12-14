#!/usr/bin/env bash
# Starts the server for the end-to-end tests on a fresh database (E2E_DB, default facets_e2e), with the
# master password set. Needs TEST_ADMIN_URL (superuser) and a built front end.
set -euo pipefail
cd "$(dirname "$0")/.."
PORT="${E2E_PORT:-8091}"
while IFS= read -r line; do export "${line?}"; done < <(scripts/fresh-db.sh "${E2E_DB:-facets_e2e}")
cargo build --quiet --bin facets
target/debug/facets migrate
printf '%s\n' "${E2E_MASTER_PASSWORD:-master-password-123}" | target/debug/facets set-password system
# Uploads of the test run: inside the build directory, named after the database.
export FILES_DIR="${FILES_DIR:-target/e2e-files-${E2E_DB:-facets_e2e}}"
export RUST_LOG="${RUST_LOG:-warn}"
export PUBLIC_URL="http://127.0.0.1:$PORT" BIND_ADDR="127.0.0.1:$PORT" LOG_FORMAT=text
# The server runs without the owner's connection, as in production.
exec env -u MIGRATE_DATABASE_URL target/debug/facets serve
