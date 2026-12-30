# Online platform — database

PostgreSQL **19**, from the official PGDG repository. Ubuntu 24.04 itself offers only version 16,
which this project does not use. Nothing runs in a container.

SQLite is not supported, not even for tests: the schema uses CHECK constraints with regular
expressions, partial and expression indexes, `jsonb`, row locks and `ON CONFLICT`.

## Tables

| Table | Holds | Deleted when |
|---|---|---|
| `users` | Name, e-mail, Argon2id hash, role, status | the player deletes the account |
| `user_profiles` | Display name, text, privacy | with the user |
| `devices` | Random installation ID, name, platform, version | with the user, or removed |
| `sessions` | SHA-256 of the access token, expiry, revocation | 30 days after ending, or 60 days unused |
| `refresh_tokens` | SHA-256 of every refresh token issued | on expiry |
| `email_codes` | Hash of a code, attempts | on use or expiry (30 minutes) |
| `login_events` | Successful and failed sign-ins, **no IP address** | after 90 days |
| `games`, `game_versions` | Editions and published versions | by hand |
| `saves` | Newest revision number per player, game and slot (0–4; 0 is the one of launchers up to 1.0.1) | with the user, or on request |
| `save_versions` | Save content, base revision, source, device | beyond the last 50 |
| `achievement_definitions` | Trophy IDs and grades | by hand |
| `user_achievements` | Unlock date and evidence | with the user |
| `leaderboards` | The 117 boards of a game | with the game |
| `score_submissions` | Every result received | with the user |
| `leaderboard_entries` | Best result of each player on each board | with the user, or rebuilt from the submissions |
| `friendships` | One row per pair, pending until accepted | by either player, or with either |
| `friend_blocks` | Who blocked whom | on request, or with either |
| `friend_settings` | What friends may see | with the user |
| `presence` | What the player is doing **now**: one row, replaced each time, no history | with the user or the device |
| `reviews` | One per player and game | by the author, or with the user |
| `comments` | Text and status | text and author are erased with the account; replies stay |
| `comment_reactions`, `comment_flags` | One per player and comment | with either |
| `moderation_actions` | Who changed what, from, to, why | kept |
| `reports`, `report_attachments` | Report, technical data; storage key of each log | after 180 days, or on request |
| `notifications` | Kind, subject, detail, English text | 90 days after being read |
| `announcements` | News | by an administrator |
| `audit_logs` | Administrative and account events | kept |

```text
users ─┬─ user_profiles            games ─┬─ game_versions
       ├─ devices ─── sessions ─── refresh_tokens
       ├─ email_codes, login_events       ├─ achievement_definitions
       ├─ saves ─── save_versions         │
       ├─ user_achievements ──────────────┤
       ├─ score_submissions ── leaderboard_entries ── leaderboards ┤
       ├─ reviews ────────────────────────┤
       ├─ comments ─┬─ reactions, flags ──┘
       │            └─ comments (replies)
       ├─ friendships, friend_blocks, friend_settings, presence
       ├─ notifications
       └─ reports ─── report_attachments
```

## Rules kept by the database itself

- Unique, ignoring case: user name and e-mail. Unique: device per account, review per player and
  game, reaction per player and comment, revision per save.
- 1 to 5 stars, known statuses and roles, text lengths, save size of 608 bytes, 32-byte hashes.
- Every relation has a foreign key. `ON DELETE CASCADE` for what belongs to the account,
  `SET NULL` for what must survive it (moderation, audit, replies).
- All times are `timestamptz`, set by the server.

`jsonb` is used once, for `reports.details`: the technical fields differ per platform. The API
accepts only the keys listed in `contracts` and limits their size.

Saves, achievements, reviews and comments refer to `games`. Another edition is a new row there,
not a new schema.

## Migrations

`migrations/sql/<id>.up.sql` and `.down.sql`, registered in `migrations/src/lib.rs`. Each one runs
in a transaction. **Never edit one that has been applied; add another.**

```bash
sonic4-online-server migrate      # applies what is missing; the systemd unit does it on start
scripts/dev.sh db                 # the same, in development
scripts/dev.sh test migrations    # runs all of them down and up again on PostgreSQL 19
```

There is no command to undo migrations in production: they would drop tables. To go back, restore
a backup ([DEPLOYMENT.md](DEPLOYMENT.md)).

After changing the schema, regenerate or edit the matching file in `src/entities/`.

## Development cluster

`scripts/dev.sh` uses PostgreSQL 19 if the system has it; otherwise it downloads the PGDG packages
into `~/.local/opt/postgresql-19`, without root, after checking the fingerprint of the signing key.
The cluster lives in `~/.local/share/sonic4-online`, listens on `127.0.0.1:54329` only and has a
random password in `pgpass`, outside the repository.

Each integration test creates its own database on that cluster and removes it afterwards.
