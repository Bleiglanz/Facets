#!/usr/bin/env bash
# Daily backup of Facets without Docker: the database, then the files directory (the order
# the README explains). Run as root by deploy/facets-backup.timer.
#   BACKUP_DIR   where the archives go          (default /var/backups/facets)
#   FILES_DIR    the directory of uploads       (default /var/lib/facets/files)
#   PGPORT       the port of the cluster        (default 5432)
#   KEEP_DAYS    archives older than this go    (default 7)
set -euo pipefail
BACKUP_DIR="${BACKUP_DIR:-/var/backups/facets}"
FILES_DIR="${FILES_DIR:-/var/lib/facets/files}"
KEEP_DAYS="${KEEP_DAYS:-7}"
export PGPORT="${PGPORT:-5432}"
TS="$(date -u +%Y%m%d-%H%M%S)"
DB="$BACKUP_DIR/facets-$TS.dump"
FILES="$BACKUP_DIR/facets-files-$TS.tar.gz"

umask 077
install -d -m 0700 "$BACKUP_DIR"
trap 'rm -f "$DB.tmp" "$FILES.tmp"' EXIT

# 1. The database, in the custom format (compressed; restore with pg_restore).
runuser -u postgres -- pg_dump -Fc --no-owner facets > "$DB.tmp"
# A dump that cannot be listed is not a backup.
pg_restore --list "$DB.tmp" > /dev/null
mv "$DB.tmp" "$DB"

# 2. The files. A file uploaded after the dump is in the archive without a row: harmless.
if [ -d "$FILES_DIR" ]; then
  tar -C "$FILES_DIR" -czf "$FILES.tmp" .
else
  tar -czf "$FILES.tmp" --files-from /dev/null     # nothing uploaded yet
fi
mv "$FILES.tmp" "$FILES"

find "$BACKUP_DIR" -maxdepth 1 -type f \( -name 'facets-*.dump' -o -name 'facets-files-*.tar.gz' \) \
  -mtime +"$KEEP_DAYS" -delete
echo "backup written: $DB ($(stat -c %s "$DB") bytes), $FILES ($(stat -c %s "$FILES") bytes)"
