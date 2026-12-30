# Online platform — installing on a server

For Ubuntu 24.04 or Debian with systemd and root access. No containers: PostgreSQL 19 and the
proxy come from their official packages, and the API is one binary run by systemd.

```text
internet ── 443 ── Caddy or nginx ── 127.0.0.1:8080 ── API ── Unix socket ── PostgreSQL 19
```

Only ports 80 and 443 are open. PostgreSQL has no network port at all.

You need a domain pointing at the server (`api.example.com` below) and an SMTP account: sign-up and
password recovery work by e-mail.

## 1. PostgreSQL 19

```bash
sudo apt install -y postgresql-common ca-certificates
sudo /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh     # adds the official PGDG repository
sudo apt install -y postgresql-19
```

Close the network port and keep the socket:

```bash
echo "listen_addresses = ''" | sudo tee /etc/postgresql/19/main/conf.d/local-only.conf
sudo systemctl restart postgresql@19-main
sudo ss -ltnp | grep postgres      # must print nothing
```

If other programs on the server use this PostgreSQL over TCP, use `'localhost'` instead.

Create the role and the database. The role has no password: PostgreSQL accepts it only from the
system user of the same name (`peer`, the default for sockets).

```bash
sudo -u postgres createuser sonic4-online
sudo -u postgres createdb --owner=sonic4-online sonic4_online
```

### If the server already has another PostgreSQL

Version 19 then gets another port, and may get no cluster at all. Check:

```bash
pg_lsclusters
```

If 19 is not listed, create it on a free port (5433 here), then start it:

```bash
sudo pg_createcluster 19 main -p 5433 --locale C.UTF-8 --encoding UTF8 --start-conf auto
sudo systemctl start postgresql@19-main
```

Do the steps above for 19 only, and leave the other cluster alone. The port is needed even with
sockets, because it is part of the socket's name. Give it everywhere:

| Where | What |
|---|---|
| manual commands | `-p 5433`, as in `sudo -u postgres createuser -p 5433 sonic4-online` |
| `DATABASE_URL` | `postgres:///sonic4_online?host=/var/run/postgresql&user=sonic4-online&port=5433` |
| backup service | the drop-in below, after `install.sh` |
| `restore.sh` | `sudo -u postgres env PGPORT=5433 OWNER=sonic4-online …` |

```bash
sudo mkdir -p /etc/systemd/system/sonic4-online-backup.service.d
printf '[Service]\nEnvironment=PGPORT=5433\n' |
  sudo tee /etc/systemd/system/sonic4-online-backup.service.d/override.conf
sudo systemctl daemon-reload
```

Without the drop-in the backup looks for the database in the other PostgreSQL and fails.

## 2. The API

Install Rust ([rustup.rs](https://rustup.rs)) and build:

```bash
sudo apt install -y git curl build-essential
git clone https://github.com/GustavoCaruzoGoncalves/sonic4-online-server.git
cd sonic4-online-server
cargo build --release --locked     # add --features s3 for S3-compatible storage
sudo deploy/install.sh
```

The first build needs about 2 GB of free memory. On a smaller server, build on another machine with
the same or an older glibc and run `sudo deploy/install.sh path/to/sonic4-online-server`.

The script creates the system user `sonic4-online`, without a shell or home folder, and installs:

| Path | |
|---|---|
| `/usr/local/bin/sonic4-online-server` | the API (the previous one is kept as `.previous`) |
| `/usr/local/lib/sonic4-online/` | `backup.sh`, `restore.sh` |
| `/etc/systemd/system/sonic4-online*` | service, daily backup, health check |
| `/etc/sonic4-online/sonic4-online.env` | configuration and secrets, `root` only, never overwritten |
| `/var/lib/sonic4-online/` | report logs |
| `/var/backups/sonic4-online/` | backups |

Edit the configuration. At least `SMTP_URL` and `MAIL_FROM` must change:

```bash
sudo nano /etc/sonic4-online/sonic4-online.env
```

| Variable | |
|---|---|
| `DATABASE_URL` | the example already uses the socket, without a password |
| `BIND_ADDR` | keep it on `127.0.0.1` |
| `TRUST_PROXY` | must be `true` in production |
| `SMTP_URL` | `smtps://user:password@host:465` or `smtp://…:587?tls=required` |
| `MAIL_FROM` | an address your SMTP provider lets you use |
| `CORS_ORIGINS` | empty, unless a web page will call the API |
| `STORAGE_BACKEND` | `local` or `s3` |
| `ENABLE_DOCS` | `false`; `true` publishes Swagger UI at `/docs` |

Start it. Migrations run by themselves before each start.

```bash
sudo systemctl enable --now sonic4-online.service sonic4-online-backup.timer sonic4-online-health.timer
systemctl status sonic4-online
curl -s http://127.0.0.1:8080/health/ready
```

The service restarts after a failure, has no privileges and can write only to its own folder.

## 3. HTTPS

**Caddy** gets and renews the certificate by itself. Install it from
[caddyserver.com](https://caddyserver.com/docs/install), then:

```bash
sudo cp deploy/Caddyfile.example /etc/caddy/Caddyfile      # change the domain
sudo systemctl reload caddy
```

If the server already runs Caddy, add the block to the existing file instead of copying over it.

**nginx**, if it is already there. The port 443 block names a certificate that does not exist yet,
and nginx rejects a configuration like that. So:

1. Copy only the **port 80** block of `deploy/nginx.conf.example` to
   `/etc/nginx/sites-available/sonic4-online`, with your domain, and enable it:
   ```bash
   sudo ln -s /etc/nginx/sites-available/sonic4-online /etc/nginx/sites-enabled/
   sudo mkdir -p /var/www/html
   sudo nginx -t && sudo systemctl reload nginx
   ```
2. Get the certificate. The hook reloads nginx after each renewal:
   ```bash
   sudo apt install -y certbot
   sudo certbot certonly --webroot -w /var/www/html -d api.example.com \
     --deploy-hook 'nginx -t && systemctl reload nginx'
   ```
3. Add the **port 443** block to the same file, then `sudo nginx -t && sudo systemctl reload nginx`.

The proxy must replace `X-Forwarded-For`, not add to it, or clients could choose their own address
and avoid the limits. Both examples do.

Firewall:

```bash
sudo ufw allow OpenSSH && sudo ufw allow 80,443/tcp && sudo ufw enable
```

## 4. Administrator

Create a normal account in the launcher, then on the server:

```bash
sudo systemd-run --pipe --wait -p User=sonic4-online \
  -p EnvironmentFile=/etc/sonic4-online/sonic4-online.env \
  /usr/local/bin/sonic4-online-server set-role YOUR_NAME admin
```

## 5. Launchers that use this server

```bash
SONIC4_ONLINE_API=https://api.example.com scripts/build-linux.sh
```

The same variable works for the Windows and Android builds. For a trial, use Online > Account >
Server in an existing launcher.

## 6. Final checks

```bash
curl -sI http://api.example.com/health/live  | head -1      # 301
curl -s  https://api.example.com/health/ready               # {"message":"ready"}
sudo ss -ltnp                                               # 8080 only on 127.0.0.1, no postgres
sudo systemctl start sonic4-online-backup && sudo ls /var/backups/sonic4-online
```

Then, from a launcher: create an account, receive the e-mail, confirm it, sync a save.

## Health and logs

| | |
|---|---|
| `/health/live` | the process answers; the health timer restarts the service if it does not |
| `/health/ready` | the database answers and the schema is current; use this for external monitoring |
| `journalctl -u sonic4-online -f` | JSON lines; the `id` is also sent to the client as `x-request-id` |

If you change the port in `BIND_ADDR`, change it in `sonic4-online-health.service` and in the proxy.

## Backup

Every day, for 14 days, in `/var/backups/sonic4-online/<date>/`: `database.dump` (`pg_dump`, custom
format), `files.tar.gz` (report logs) and `SHA256SUMS`. With S3 storage the logs are not included;
use the bucket's own versioning.

**Copy these folders to another machine.** A backup on the same disk does not survive losing it.
They contain e-mail addresses and saves, so encrypt the copy.

## Restore

`restore.sh` checks the checksums and always creates a **new** database and folder. It never
touches the current ones.

```bash
sudo -u postgres env OWNER=sonic4-online /usr/local/lib/sonic4-online/restore.sh \
  /var/backups/sonic4-online/DATE sonic4_online_restored /var/tmp/sonic4-files
```

With PostgreSQL on another port, add `PGPORT=5433` after `env`, and `-p 5433` to `psql` below.
`postgres` must be able to read the backup folder; copy it to a readable place first if it cannot.

Look at the result, then switch:

```bash
sudo systemctl stop sonic4-online
sudo -u postgres psql -c 'ALTER DATABASE sonic4_online RENAME TO sonic4_online_old' \
                      -c 'ALTER DATABASE sonic4_online_restored RENAME TO sonic4_online'
sudo mv /var/lib/sonic4-online/files /var/lib/sonic4-online/files.old
sudo mv /var/tmp/sonic4-files /var/lib/sonic4-online/files
sudo chown -R sonic4-online: /var/lib/sonic4-online/files
sudo systemctl start sonic4-online
```

Delete the old ones only when everything works. Try a restore once before you need it.

## Updating

```bash
sudo systemctl start sonic4-online-backup
cd sonic4-online-server && git pull && cargo build --release --locked && sudo deploy/install.sh
```

It replaces the binary and restarts the service, which migrates the database. To go back when the
update brought no migration, put `/usr/local/bin/sonic4-online-server.previous` in place and
restart. If it did, restore the backup too.

PostgreSQL: minor versions come with `apt upgrade`. For a new major version, back up and follow
`pg_upgradecluster`.

## Problems

| Message | Cause |
|---|---|
| `production needs TRUST_PROXY=true` | see the configuration table |
| `SMTP_URL is required in production` | sign-up depends on e-mail |
| `Peer authentication failed` | the role name must equal the system user, `sonic4-online` |
| `cannot load certificate` from `nginx -t` | the port 443 block was added before the certificate; see section 3 |
| the backup says the database does not exist | another PostgreSQL answered; set `PGPORT`, section 1 |
| `https_required` | the request skipped the proxy, or it does not send `X-Forwarded-Proto` |
| `/health/ready` answers 503 | database down or not migrated; see `journalctl` |
