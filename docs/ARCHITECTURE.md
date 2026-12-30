# Online platform — architecture

Accounts, synced progress, achievements, reviews, comments, problem reports and news for
Sonic 4 Recompiled. The launchers for Windows, Linux and Android use the same API.

**The game does not depend on any of this.** Without a server, an account or a connection, the
launcher installs and starts the game and reads local saves exactly as before.

## Parts

```text
launcher/          egui interface, one code base for Windows, Linux and Android
  src/online/        state, settings, background sync, technical data for reports
  src/ui/online/     the screens and the Discord row
      │ Rust calls, no JNI
online-client/     blocking HTTP client, session, cache, save sync, log collection
      │ HTTPS + JSON, /api/v1
server/            Axum API
  contracts/         request and response types, save format, achievement table, log filter
  migrations/        versioned PostgreSQL schema
      │ SeaORM                    │ object_store
PostgreSQL 19                     report logs (folder, or S3 with --features s3)
```

`server/contracts` is compiled into the server and the client. A field cannot change on one side
only, and both sides run the same save parser and the same log filter. The save rules, the
achievement table, the privacy policy version and the Discord invite live there too.

Android runs the same Rust launcher as a `NativeActivity`, so there is no second network
implementation in Java and the online features add nothing to JNI.

### Server layers

| Folder | Does |
|---|---|
| `routes/` | HTTP only: decode, check the role, call one service, encode. Declares OpenAPI. |
| `middleware/` | Bearer authentication, client address, JSON errors, HTTPS requirement |
| `services/` | Rules, one module per area |
| `repositories/` | Queries used by several services |
| `entities/` | SeaORM entities |
| `security/` | Argon2id, tokens, rate limits, text checks |
| `storage.rs`, `mail.rs` | Files and e-mail behind a small interface |

SeaORM builds every query. The one exception is the DDL in `migrations/sql/`, plain PostgreSQL
because it uses CHECK constraints and partial and expression indexes.

## Save synchronisation

What is synced is the game's own file. `SDATA000.DAT` has 608 bytes: a magic number, an MD5 and a
big-endian payload with lives, 17 acts, 7 special stages and counters. `PARAM.SFO` goes with it,
because the runtime treats a save folder without it as empty and starts over. The server parses
every upload and refuses a wrong size, magic number, checksum or out-of-range value.

Three facts decide what happens. No clock is compared.

| This device | Last revision synced here | Newest online | Result |
|---|---|---|---|
| no save | any | exists | download |
| has a save | never synced | none | upload |
| same content as online | any | exists | already in sync |
| unchanged since the last sync | known | newer | download |
| changed | equals the newest online | exists | upload |
| changed | known | also changed | **conflict** |
| has a save | never synced | exists, different | **conflict** |
| has a save | known | deleted by the player | waits for a manual sync |

- An upload names the revision it is based on. The server takes a row lock and compares it with
  the newest one, so of two simultaneous uploads one wins and the other gets `409 save_conflict`.
- In a conflict both saves are shown and the player chooses. The one not chosen stays: online in
  the history, or on the device in `Backups/Online/`.
- Before replacing a local save the client copies it aside (the last 20 are kept), checks that
  the game is closed and that the file did not change meanwhile, and writes atomically.
- The last 50 revisions stay online. Restoring one creates a new revision.
- Automatic sync runs when the launcher opens, after each game and every 15 minutes. It can be
  turned off when signing in or in Progress. Deleting the online saves also stops it from
  uploading again until the player asks.

Settings are not synced: resolution, graphics backend and controls belong to each device.

## Accounts and games on one device

`Config/Online/profiles.json` lists the accounts of the device, or, on the Switch, the users of the console. The first one keeps the save
that was there (`gamedata/`); the others have `gamedata/profiles/<id>/`, and further games `slots/<n>/` below that. Each has its own save and
trophy file. Switching ends one session file and opens another: tokens are kept per account, in the same place and with the same
permissions as before. The game and the launcher read the same list, so a change in one is seen by the other.

## Achievements

The source of truth is the game's trophy set, `NPWR00954`, 12 trophies, recorded by the runtime.
The server stores only IDs and grades. Names, descriptions and icons come from the player's own
`TROPHY.TRP`.

The game runs on the player's machine, so the server cannot prove an unlock. Each one is labelled:

| `evidence` | Meaning |
|---|---|
| `client_reported` | The device says so |
| `save_corroborated` | The synced save also shows it. The save comes from the same device, so this is consistency, not proof |
| `server_verified` | Contender only: the server counted a score and a time for all 24 stages. A client claim of that trophy is ignored |

The first recorded date wins. The game also takes what the account
already has, before it starts and at the title screen, so an achievement is not counted or shown again on another device. Those
are marked in the local file as brought from the account.

## Rankings

The game's own boards are kept: 0–115, plus a total at 116. A result is stored even when it is not ranked. The launcher and the game use the same session. Details: [LEADERBOARD_ARCHITECTURE.md](LEADERBOARD_ARCHITECTURE.md).

## Reports

The notice is shown before anything is collected. Pressing the send button after ticking the
agreement collects the technical data, filters the logs and sends everything in one request.
Without agreement nothing is read or sent, and the server refuses a report without it. Details:
[SECURITY.md](SECURITY.md).

## Behaviour without a connection

`online-client` runs every call on its own thread and hands the result back to the interface,
which never waits. Reads are retried twice with growing pauses; writes are not repeated unless
repeating them is harmless. Leaving a screen cancels its request. The account's last known data is
shown from the local cache with its date. An expired access token is renewed once for all waiting
calls; if the session was ended, the launcher asks for a new sign-in and keeps everything local.

## Which server a launcher uses

In this order: the environment variable `SONIC4_ONLINE_API`, the player's setting (Online >
Account > Server), the address compiled in with `SONIC4_ONLINE_API=https://… cargo build`, and in
debug builds `http://127.0.0.1:8080`. A release built without an address says that no server is
configured and disables nothing else.

## Decisions

| Decision | Reason |
|---|---|
| Opaque tokens, stored as SHA-256 | Revocable at once; a leaked database contains no usable token |
| Codes by e-mail instead of links | The launcher needs no web page and no URL handler |
| Save content in the database | About 3 KB each; it changes in the same transaction as its revision |
| Report logs outside the database | Up to 1 MB per report, deleted by age |
| Rate limits in memory | One process serves the platform. With several, each would count separately |
| Notifications by polling | A count is cheap. Push would fit behind `services/news.rs` |
| No containers | Project decision: systemd and the system's PostgreSQL |

## Feature matrix

State on 2026-12-23. "seen" means used by hand in the running launcher; "built" means the screen
exists there but was not used by hand; it is the same code on every platform. Android was checked on a
Moto G42 (Android 16) with a separate test app and no game installed. The desktop column was checked on Linux; the Windows build was started
under Wine and signed in, not tried on a real Windows.

| Feature | Implemented | Automated tests | Desktop | Android | Notes |
|---|---|---|---|---|---|
| Discord | yes | — | seen | seen | Invite in `server/contracts`; checked with Discord: same server, no expiry |
| Sign-up, e-mail confirmation | yes | yes | seen | built |  |
| Sign-in, sign-out, session renewal | yes | yes | seen | seen |  |
| Password recovery | yes | yes | seen | built |  |
| Password and e-mail change | yes | yes | built | built | Covered by API and client tests; the forms were not clicked through |
| Account deletion | yes | yes | built | built | As above |
| Public and private profile | yes | yes | seen | built |  |
| Devices, access history | yes | yes | seen | seen |  |
| Save sync, automatic and manual | yes | yes | seen | seen | With copies of a real save |
| Conflict choice, backup of the other save | yes | yes | seen | built |  |
| Revision history and restore | yes | yes | seen | built | Restore button covered by tests only |
| Achievements | yes | yes | seen | seen | Evidence labels, no certification |
| Statistics | yes | yes | seen | seen |  |
| Star reviews | yes | yes | seen | seen |  |
| Comments, replies, reactions, flags | yes | yes | seen | seen | Replies, reactions and flags covered by tests only |
| Problem reports with technical data | yes | yes | seen | seen |  |
| Notifications and announcements | yes | yes | seen | seen | Polling, no push |
| Offline behaviour | yes | yes | seen | seen |  |
| Rankings, result upload, Contender | yes | yes | seen | built | Linux game and launcher checked; Windows and Android runtimes carry the same network code |
| Friends, presence, privacy | yes | yes | seen | seen | 2026-12-29: Linux, Windows under Wine, Moto G75. Switch not yet |
| Several accounts and games on a device | yes | yes | seen | seen | As above |
| Account window on the title screen | yes | — | seen | seen | As above |
| Moderation and administration | yes | yes | — | — | API and command line only; no panel |
| Published game versions | yes | yes | — | — | API only; the launcher still updates from GitHub Releases |
| Attachments on S3 | yes | no | — | — | Compiles with `--features s3`; not tested against a bucket |

### Pending

- Choose a domain, an SMTP account and install on the server; nothing has been published.
- A web panel for moderators. The endpoints exist.
- Real-time or push notifications.
