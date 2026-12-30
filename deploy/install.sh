#!/usr/bin/env bash
# Installs or updates the API on a server with systemd. Run as root, on that server, after
# PostgreSQL is set up (docs/online-platform/DEPLOYMENT.md). It never overwrites the
# configuration and does not start the service on the first installation.
#
#   deploy/install.sh [path to the sonic4-online-server binary]
#
# DESTDIR=/some/folder copies the files there and changes nothing else.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
binary="${1:-$here/../target/release/sonic4-online-server}"
root="${DESTDIR:-}"
user=sonic4-online
[ -x "$binary" ] || { echo "error: $binary not found; run cargo build --release" >&2; exit 1; }
[ -n "$root" ] || [ "$(id -u)" = 0 ] || { echo "error: run as root" >&2; exit 1; }

if [ -z "$root" ] && ! getent passwd $user >/dev/null; then
    useradd --system --user-group --no-create-home --home-dir /var/lib/sonic4-online --shell /usr/sbin/nologin $user
fi
install -d "$root"/usr/local/{bin,lib/sonic4-online} "$root/etc/systemd/system"
install -d -m 0700 "$root/etc/sonic4-online" "$root/var/backups/sonic4-online"
[ -n "$root" ] || chown $user:$user /var/backups/sonic4-online

current="$root/usr/local/bin/sonic4-online-server"
[ ! -f "$current" ] || cp -p "$current" "$current.previous"
install -m 0755 "$binary" "$current.new"
mv "$current.new" "$current"
install -m 0755 "$here/backup.sh" "$here/restore.sh" "$root/usr/local/lib/sonic4-online/"
guide="$here/../docs/DEPLOYMENT.md"
[ -f "$guide" ] || guide="$here/../../docs/online-platform/DEPLOYMENT.md"
[ ! -f "$guide" ] || install -D -m 0644 "$guide" "$root/usr/local/share/doc/sonic4-online/DEPLOYMENT.md"
install -m 0644 "$here"/*.service "$here"/*.timer "$root/etc/systemd/system/"
if [ ! -e "$root/etc/sonic4-online/sonic4-online.env" ]; then
    install -m 0600 "$here/sonic4-online.env.example" "$root/etc/sonic4-online/sonic4-online.env"
    echo "Fill in /etc/sonic4-online/sonic4-online.env, then:"
    echo "  systemctl enable --now sonic4-online.service sonic4-online-backup.timer sonic4-online-health.timer"
fi
[ -z "$root" ] || exit 0
systemctl daemon-reload
systemctl try-restart sonic4-online.service
