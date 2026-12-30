# Online platform — security and privacy

## Accounts

- **Passwords**: Argon2id, 19 MiB and 2 passes. At least 10 characters; the user name,
  a few very common passwords and repeated characters are refused. At most four are hashed at a time, so a flood cannot use up the memory.
- **Access token**: 256 random bits, valid for 15 minutes.
- **Refresh token**: valid for 60 days and **once**. Using one twice ends the session, because one
  of the two users is not the player.
- **Codes by e-mail**: 8 characters, 30 minutes, 5 attempts.
- The database stores only SHA-256 of tokens and codes.
- Changing the password signs out the other devices; recovering it signs out all of them.
- Changing the password or e-mail and deleting the account ask for the current password.
- **Failed sign-ins**: 10 in 15 minutes block the account for new devices. Devices already linked
  can still sign in, so nobody can lock a player out by guessing.
- Sign-in, recovery, sign-up and e-mail change answer the same, in similar time, whether or not an
  e-mail has an account.

The session file of the launcher is readable only by the user's system account (mode 0600 on
Linux, the app's private folder on Android, the user profile on Windows). The launcher contains no
secret and no administrative credential.

## Permissions

`user`, `moderator`, `admin`, checked on the server for each request from the database, never from
the request body. Requests with unknown fields are refused, so sending `"role": "admin"` fails.
Administrators can only be created on the server:

```bash
sonic4-online-server set-role <username> admin
```

Queries for personal data always filter by the signed-in account. Something that belongs to
someone else answers `404`, as if it did not exist.

## Requests

- Limits per address or account; the full list is in [API_REFERENCE.md](API_REFERENCE.md).
- Bodies of at most 64 KB, except reports. Requests end after 20 seconds.
- In production the API refuses plain HTTP (`https_required`), sends HSTS and does not start
  without `TRUST_PROXY=true`, so it always sits behind the HTTPS proxy.
- CORS allows no origin unless `CORS_ORIGINS` lists it.
- SMTP in production must be encrypted, unless it is on the same machine.
- Logs contain method, path, status and duration. No headers, bodies or query strings.

## Friends and presence

- Only accepted friends see a player's state. It is empty for anyone else, and for a blocked player there is no answer that tells a
  block from a refused request.
- Four settings, applied on the server when a friend reads: online, stage, time in the stage, last played. Another turns requests off.
- The launcher and the game send what the player does while signed in: launcher, menu, or the stage number. One row per player,
  replaced each time, removed after 30 days without playing; no history is kept. With the state hidden, or without friends, the
  server stores none of it.

## Published text

Everything is plain text and no launcher renders markup. The server removes invisible characters
and text-direction tricks, refuses HTML tags and repetitive text, and sends anything with a link
to a moderator first. Publishing needs a confirmed e-mail. Three reports from players hide a
comment until a moderator looks at it.

A removed comment disappears for players but stays available to moderators, with who removed it and
why.

## Problem reports

The player reads this in the launcher, in all 16 languages, before anything is collected:

| | |
|---|---|
| **Collected** | System and kernel version, device model or processor, memory, graphics card and driver, Vulkan version and extensions, resolution, audio system, versions of game and launcher, how the last game started and ended, frame rate, the end of the launcher and game logs |
| **Never collected** | Passwords, tokens, personal files, serial numbers, advertising identifiers |
| **Used for** | Finding and fixing problems in this project |
| **Read by** | Moderators and administrators. Opening one is recorded |
| **Kept** | 180 days, then deleted automatically |
| **Deleted earlier** | In the launcher, or with the code shown after sending, without an account |

The technical data is required. Without agreement the report cannot be sent and nothing is read.

At most four logs of 256 KB each. Tokens, passwords, keys, e-mail addresses, public IPv4
addresses and personal paths are removed before sending and again on arrival.

If the notice changes, raise `DIAGNOSTICS_POLICY_VERSION` in `server/contracts/src/lib.rs`. The
server then refuses reports from launchers that show the old one.

The installation number is random and differs from the one that links devices to accounts, so an
anonymous report cannot be matched to a player.

## What is not protected

- **Achievements and saves can be forged** by editing files on the player's own machine. They are
  labelled, not certified. Ranking results have the same limit: the server refuses what the game
  cannot produce and holds unusual values, but it cannot prove a run. Do not base prizes on them.
  Contender on the account is counted from registered results; the game's own trophy still follows
  the save.
- **A user name can be tested for availability** when signing up. The name is public anyway;
  e-mail addresses cannot be tested.
- **Rate limits are in memory**: a restart resets them, and several processes would not share them.
- If the answer to a token renewal is lost on the way, the next attempt counts as reuse and the
  player has to sign in again.
- Report logs are filtered by patterns. Something personal in an unexpected format can get through,
  which is why access is limited and recorded.

## Checks before a release

```bash
cd server && cargo audit
scripts/dev.sh test && scripts/dev.sh test-client
```

State on 2026-12-22: no known vulnerability in the dependencies of the server (408) and the client
(376). One warning without a fix: `chrono` is no longer maintained (RUSTSEC-2026-0543). SeaORM uses
it too, so replacing it has to wait for SeaORM. A pattern search found no secret in the new code.
