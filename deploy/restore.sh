#!/usr/bin/env bash
# Restores a backup into a NEW database and a NEW files folder. It refuses to touch existing
# data: check the result, then point the service at it (docs/online-platform/DEPLOYMENT.md).
#
#   restore.sh <backup folder> <new database> [<new files folder>]
#
# Needs a role that may create databases; set OWNER to hand the database to the service role.
set -euo pipefail
[ $# -ge 2 ] || { sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 2; }
backup=$1 database=$2 files=${3:-}
unset PGDATABASE

(cd "$backup" && sha256sum --quiet -c SHA256SUMS)
if [ -n "$files" ] && [ -e "$files" ] && [ -n "$(ls -A "$files")" ]; then
    echo "error: $files is not empty" >&2
    exit 1
fi
createdb --maintenance-db=postgres ${OWNER:+--owner="$OWNER"} "$database" # fails if it exists
if ! pg_restore --no-owner --no-privileges ${OWNER:+--role="$OWNER"} --single-transaction --exit-on-error \
    --dbname="$database" "$backup/database.dump"; then
    dropdb --maintenance-db=postgres "$database"
    exit 1
fi
if [ -n "$files" ] && [ -f "$backup/files.tar.gz" ]; then
    mkdir -p "$files"
    tar -C "$files" -xzf "$backup/files.tar.gz"
fi
echo "restored into database $database${files:+ and $files}"
