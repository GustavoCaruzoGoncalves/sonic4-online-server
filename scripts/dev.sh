#!/usr/bin/env bash
# Local PostgreSQL and API, without containers and without root.
#
#   scripts/dev.sh up        install PostgreSQL if needed, start it, migrate, run the API
#   scripts/dev.sh db        the same, but stop before running the API
#   scripts/dev.sh down      stop PostgreSQL (data is kept)
#   scripts/dev.sh status    show what is running
#   scripts/dev.sh psql      open a shell on the development database
#   scripts/dev.sh test      run every test, with the database tests on this cluster
#   scripts/dev.sh test-client   the same for ../online-client
#
# Data, password and logs live in $S4_ONLINE_HOME (default ~/.local/share/sonic4-online),
# outside the repository. The cluster listens on 127.0.0.1 only.
set -euo pipefail

PG_MAJOR=19
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STATE="${S4_ONLINE_HOME:-$HOME/.local/share/sonic4-online}"
PORT="${S4_PG_PORT:-54329}"
PREFIX="$HOME/.local/opt/postgresql-$PG_MAJOR"
CLUSTER="$STATE/pg$PG_MAJOR"
# Fingerprint published at https://www.postgresql.org/download/linux/ubuntu/
PGDG_KEY_FPR=B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8

say() { printf '\033[1m==> %s\033[0m\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

find_pg() {
    if [ -x "/usr/lib/postgresql/$PG_MAJOR/bin/postgres" ]; then
        PGBIN="/usr/lib/postgresql/$PG_MAJOR/bin"
        PGSHARE="/usr/share/postgresql/$PG_MAJOR"
    elif [ -x "$PREFIX/usr/lib/postgresql/$PG_MAJOR/bin/postgres" ]; then
        PGBIN="$PREFIX/usr/lib/postgresql/$PG_MAJOR/bin"
        PGSHARE="$PREFIX/usr/share/postgresql/$PG_MAJOR"
        PGLIBS="$PREFIX/usr/lib/$(uname -m)-linux-gnu"
    else
        return 1
    fi
}

# Runs a PostgreSQL tool; the private libpq is visible to that process only.
pg() {
    local tool=$1
    shift
    LD_LIBRARY_PATH="${PGLIBS:-}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        PGPASSFILE="$STATE/pgpass" PGHOST=127.0.0.1 PGPORT="$PORT" PGUSER=sonic4 "$PGBIN/$tool" "$@"
}

install_pg() {
    find_pg && return
    for tool in apt-get dpkg-deb gpg curl; do
        command -v "$tool" >/dev/null || die "$tool is missing; install PostgreSQL $PG_MAJOR from https://www.postgresql.org/download/"
    done
    local suite
    suite="$(. /etc/os-release && echo "${UBUNTU_CODENAME:-$VERSION_CODENAME}")-pgdg"
    say "Downloading PostgreSQL $PG_MAJOR from the PGDG repository ($suite) into $PREFIX"
    local tmp
    tmp="$(mktemp -d)"
    mkdir -p "$tmp"/{lists/partial,cache/archives/partial,debs,etc}
    curl -fsSo "$tmp/key.asc" https://www.postgresql.org/media/keys/ACCC4CF8.asc
    gpg --homedir "$tmp/etc" --show-keys --with-colons "$tmp/key.asc" 2>/dev/null | grep -q "^fpr:.*:$PGDG_KEY_FPR:" \
        || die "the PGDG signing key does not have the expected fingerprint"
    gpg --homedir "$tmp/etc" --dearmor <"$tmp/key.asc" >"$tmp/pgdg.gpg" 2>/dev/null
    echo "deb [signed-by=$tmp/pgdg.gpg] https://apt.postgresql.org/pub/repos/apt $suite main $PG_MAJOR" >"$tmp/pgdg.list"
    # apt checks the repository signature and every package hash; only its paths are private.
    local apt=(apt-get -qq -o Dir::Etc::sourcelist="$tmp/pgdg.list" -o Dir::Etc::sourceparts=- -o Dir::State::lists="$tmp/lists"
        -o Dir::Cache="$tmp/cache" -o Debug::NoLocking=1 -o APT::Sandbox::User="$(id -un)")
    "${apt[@]}" update
    (cd "$tmp/debs" && "${apt[@]}" download "postgresql-$PG_MAJOR" "postgresql-client-$PG_MAJOR" libpq5)
    mkdir -p "$PREFIX"
    local deb
    for deb in "$tmp"/debs/*.deb; do dpkg-deb -x "$deb" "$PREFIX"; done
    find_pg || die "PostgreSQL was not unpacked where expected"
    local missing
    rm -rf "$tmp"
    missing="$(LD_LIBRARY_PATH="$PGLIBS" ldd "$PGBIN/postgres" "$PGBIN/psql" | grep 'not found' || true)"
    [ -z "$missing" ] || die "missing system libraries:
$missing"
}

start_db() {
    install_pg
    umask 077
    mkdir -p "$STATE/run"
    if [ ! -f "$CLUSTER/PG_VERSION" ]; then
        say "Creating the cluster in $CLUSTER"
        local password
        password="$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')"
        printf '127.0.0.1:%s:*:sonic4:%s\n' "$PORT" "$password" >"$STATE/pgpass"
        printf '%s' "$password" >"$STATE/pgpw.tmp"
        pg initdb -D "$CLUSTER" -L "$PGSHARE" -U sonic4 --auth=scram-sha-256 --pwfile="$STATE/pgpw.tmp" -E UTF8 --locale=C.UTF-8 >"$STATE/initdb.log"
        rm -f "$STATE/pgpw.tmp"
        cat >>"$CLUSTER/postgresql.conf" <<CONF
port = $PORT
listen_addresses = '127.0.0.1'
unix_socket_directories = '$STATE/run'
CONF
    fi
    if ! pg pg_ctl -D "$CLUSTER" status >/dev/null; then
        say "Starting PostgreSQL on 127.0.0.1:$PORT"
        pg pg_ctl -D "$CLUSTER" -l "$STATE/postgres.log" -w start >/dev/null
    fi
    pg psql -d postgres -Atc "SELECT 1 FROM pg_database WHERE datname = 'sonic4_online'" | grep -q 1 || pg createdb sonic4_online
}

env_for_api() {
    local password
    password="$(cut -d: -f5 "$STATE/pgpass")"
    export DATABASE_URL="postgres://sonic4:$password@127.0.0.1:$PORT/sonic4_online"
    export APP_ENV=development
    export BIND_ADDR="${BIND_ADDR:-127.0.0.1:8080}"
    export STORAGE_DIR="${STORAGE_DIR:-$STATE/files}"
    export MAIL_DIR="${MAIL_DIR:-$STATE/mail}"
}

case "${1:-}" in
up)
    start_db
    env_for_api
    cd "$HERE"
    cargo run -- migrate
    say "API on http://$BIND_ADDR  |  docs on http://$BIND_ADDR/docs  |  e-mails in $MAIL_DIR"
    exec cargo run -- serve
    ;;
db)
    start_db
    env_for_api
    cd "$HERE"
    cargo run -- migrate
    ;;
down)
    find_pg || die "PostgreSQL $PG_MAJOR is not installed"
    pg pg_ctl -D "$CLUSTER" -m fast -w stop
    ;;
status)
    find_pg || die "PostgreSQL $PG_MAJOR is not installed"
    pg postgres --version
    pg pg_ctl -D "$CLUSTER" status || true
    curl -fsS "http://${BIND_ADDR:-127.0.0.1:8080}/health/ready" || echo "API: not running"
    ;;
psql)
    start_db
    shift
    pg psql -d sonic4_online "$@"
    ;;
test)
    start_db
    env_for_api
    export TEST_DATABASE_URL="${DATABASE_URL%/*}/postgres"
    cd "$HERE"
    shift
    cargo test --workspace "$@"
    ;;
test-client)
    start_db
    env_for_api
    export TEST_DATABASE_URL="${DATABASE_URL%/*}/postgres"
    cd "$HERE/../online-client" 2>/dev/null || die "the client is only in the main project"
    shift
    cargo test "$@"
    ;;
*)
    sed -n '2,14s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"
    exit 2
    ;;
esac
