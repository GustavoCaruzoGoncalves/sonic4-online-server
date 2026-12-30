#!/usr/bin/env bash
# Writes one timestamped folder with the database (pg_dump custom format), the stored files and
# their checksums. The connection comes from PGHOST, PGDATABASE and the other libpq variables.
#
#   BACKUP_DIR=/path [STORAGE_DIR=/path] [KEEP_DAYS=14] backup.sh
set -euo pipefail
umask 077
: "${BACKUP_DIR:?set BACKUP_DIR}" "${PGDATABASE:?set PGDATABASE}"

name="$(date -u +%Y%m%dT%H%M%SZ)"
partial="$BACKUP_DIR/.partial-$name"
mkdir -p "$partial"
trap 'rm -rf "$partial"' EXIT

# Database first: a file added in between is then an orphan, never a missing attachment.
pg_dump --format=custom --no-owner --no-privileges --file="$partial/database.dump"
pg_restore --list "$partial/database.dump" >/dev/null
if [ -d "${STORAGE_DIR:-}" ]; then
    tar -C "$STORAGE_DIR" -czf "$partial/files.tar.gz" .
fi
(cd "$partial" && sha256sum -- * >SHA256SUMS)
mv "$partial" "$BACKUP_DIR/$name"
echo "$BACKUP_DIR/$name"

find "$BACKUP_DIR" -mindepth 1 -maxdepth 1 -type d -name '20??????T??????Z' -mtime "+${KEEP_DAYS:-14}" -exec rm -rf {} +
