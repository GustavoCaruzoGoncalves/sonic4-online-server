# Sonic 4 Recompiled — online server

> Sonic the Hedgehog, its characters, names and trademarks are the property of SEGA. This is an
> unofficial fan project, not affiliated with, authorized, sponsored or endorsed by SEGA. Its
> maintainer neither owns nor claims any rights to Sonic.

The server behind the optional online features of
[Sonic 4 Episode I Recompiled](https://github.com/GustavoCaruzoGoncalves/sonic-4-episode-1-definitive-edition-recompiled):
accounts, friends and what they are playing, synced saves, achievements, rankings, reviews, comments and
problem reports. Rust, Axum, SeaORM and PostgreSQL 19.

- **The game never needs it.** It runs without a server, an account or a connection.
- **You can read what is kept about you:** [Security and privacy](docs/SECURITY.md).
- **You can run your own.** The launcher accepts another address: see [Installing on a server](docs/DEPLOYMENT.md).
- There is no game data here, and the server never receives any. It is not PSN and does not use PSN accounts.

## Run it locally

On Ubuntu or Debian, with Rust, `curl`, `gpg` and `liburing2`. No root, no containers.

```bash
scripts/dev.sh up
```

The first time it downloads PostgreSQL 19 from the official PGDG repository into your home folder. Then it
starts a private cluster, applies the migrations and runs the API:

| | |
|---|---|
| API | <http://127.0.0.1:8080/api/v1> |
| Swagger UI | <http://127.0.0.1:8080/docs> |
| E-mails | written to `~/.local/share/sonic4-online/mail`, one file each; sign-up codes are there |

```bash
scripts/dev.sh test          # every test, each with its own PostgreSQL database; no mocks
scripts/dev.sh status        # what is running
scripts/dev.sh psql          # SQL shell
scripts/dev.sh down          # stop PostgreSQL, keep the data
```

On other systems install PostgreSQL 19, copy `.env.example` to `.env`, load it and use `cargo run -- migrate`
and `cargo run -- serve`. To make yourself administrator: `cargo run -- set-role YOUR_NAME admin`.

## Layout

```text
contracts/    types, save format and rules shared with the launchers
migrations/   versioned schema (SQL, up and down)
src/          routes → services → repositories → entities
tests/        integration tests: real HTTP router, real PostgreSQL
scripts/      dev.sh
deploy/       systemd units, installer, backup, restore, Caddy and nginx examples
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [API reference](docs/API_REFERENCE.md)
- [Database](docs/DATABASE.md)
- [Security and privacy](docs/SECURITY.md)
- [Rankings](docs/LEADERBOARD_ARCHITECTURE.md) and [how results are checked](docs/SECURITY_AND_VALIDATION.md)
- [Installing on a server](docs/DEPLOYMENT.md)

The documents name some folders of the main project (`launcher/`, `online-client/`, `server/`, which is this repository).

## About this repository

The server is developed with the game and copied here, so this history has one commit for each version, and a
pull request is applied there first. See [CONTRIBUTING.md](CONTRIBUTING.md). To report a vulnerability, see
[SECURITY.md](SECURITY.md).

[MIT](LICENSE).
