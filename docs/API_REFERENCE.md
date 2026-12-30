# Online platform — API reference

Base path `/api/v1`, JSON in both directions, times in UTC (RFC 3339). The complete schemas are in
Swagger UI at `/docs` (on in development) and in `sonic4-online-server openapi`. The tables below
come from that document.

## Conventions

**Authentication**: `Authorization: Bearer <access token>`. "Optional" means the answer has more in
it when signed in.

**Pages**: `?page=1&per_page=20`, at most 100. The answer has `items` and `page` with the total.

**Errors** always have this form; `fields` only appears for `validation_failed`:

```json
{ "code": "validation_failed", "message": "…", "fields": { "stars": "choose 1 to 5 stars" } }
```

| Status | Codes | What a client does |
|---|---|---|
| 400 | `invalid_json`, `invalid_query`, `invalid_code` | fix the request |
| 401 | `not_signed_in`, `invalid_token` | renew the token once, then ask to sign in |
| 401 | `invalid_credentials`, `invalid_refresh_token` | ask to sign in |
| 403 | `account_suspended`, `email_not_verified`, missing role, `https_required` | explain |
| 404 | `not_found` | also used for what belongs to someone else |
| 409 | `save_conflict`, `username_taken`, … | let the player decide |
| 413, 422 | too large, `validation_failed` | show `fields` |
| 429 | `rate_limited` | wait for `Retry-After` seconds |

**Request ID**: every answer has `x-request-id`; the server log has the same value.

**Versioning**: new optional fields may appear in answers under `/api/v1`, and clients must ignore
those they do not know. Requests with unknown fields are refused. Anything incompatible goes to
`/api/v2`.

## Session

1. `POST /auth/register`, then the code from the e-mail in `/auth/email/verify` after signing in.
2. `POST /auth/login` with a random `install_id` chosen once by the launcher. The answer has an
   access token (15 minutes) and a refresh token (60 days).
3. `POST /auth/refresh` returns a new pair. The old refresh token stops working; using it again
   ends the session.

## Uploading a save

```json
POST /api/v1/saves/sonic4-ep1/versions
{ "base_revision": 7, "sdata": "<base64, 608 bytes>", "param_sfo": "<base64>" }
```

`base_revision` is the revision this progress was made from, or `null`. If the account has a newer
one, the answer is `409 save_conflict` with that revision in `remote`, and nothing changes. After
the player chose the local save, send it again with the newest revision and
`"resolves_conflict": true`.

## Limits

| What | Limit | Counted per |
|---|---|---|
| Everything | 300 per minute | address |
| Sign-in | 20 per 5 minutes | address |
| Sign-up | 5 per hour | address |
| Token renewal | 60 per 5 minutes | address |
| Codes requested | 5 per hour | address and account |
| Codes tried | 10 per 15 minutes | address or account |
| Password confirmation | 10 per 15 minutes | account |
| Save uploads, achievement syncs | 30 per 10 minutes each | account |
| Ranking results | 240 per 10 minutes, 20 per request | account |
| Comments | 5 per minute, 100 per day | account |
| Friend requests | 30 per hour | account |
| Other changes to friends | 120 per hour | account |
| Presence | 60 per 5 minutes | account |
| Reviews | 10 per hour | account |
| Reactions | 60 per minute | account |
| Flags | 20 per hour | account |
| Reports | 5 per hour | address |

## Endpoints

### Account, profile and devices

| | Path | Signed in | |
|---|---|---|---|
| POST | `/api/v1/auth/email/change` | yes | Sends a code to the new address. |
| POST | `/api/v1/auth/email/change/confirm` | yes | Switches to the new address. |
| POST | `/api/v1/auth/email/resend` | yes | Sends a new confirmation code. |
| POST | `/api/v1/auth/email/verify` | yes | Confirms the address with the code. |
| POST | `/api/v1/auth/login` | no | Signs in and links the device. Signing in again on a device ends its previous session. |
| POST | `/api/v1/auth/logout` | yes | Ends this session. |
| POST | `/api/v1/auth/password/change` | yes | Changes the password and signs out the other devices. |
| POST | `/api/v1/auth/password/forgot` | no | E-mails a recovery code, if the address has an account. |
| POST | `/api/v1/auth/password/reset` | no | Sets a new password with the code and signs out every device. |
| POST | `/api/v1/auth/refresh` | no | Exchanges a refresh token for a new pair. Each one works once; reusing it ends the session. |
| POST | `/api/v1/auth/register` | no | Creates an account and e-mails a confirmation code. The answer is the same when the address already has an account. |
| GET | `/api/v1/devices` | yes | Devices linked to the account, most recent first. |
| POST | `/api/v1/devices/sign-out-others` | yes | Ends every session except this one. |
| DELETE | `/api/v1/devices/{id}` | yes | Unlinks a device and ends its sessions. Its saves stay. |
| PATCH | `/api/v1/devices/{id}` | yes | Renames a device. |
| POST | `/api/v1/devices/{id}/sign-out` | yes | Ends the device's sessions but keeps it linked. |
| PUT | `/api/v1/profiles/me` | yes | Replaces the profile and its privacy settings. |
| GET | `/api/v1/profiles/{username}` | no | A profile as anyone sees it. |
| GET | `/api/v1/users/me` | yes | The signed-in account. |
| DELETE | `/api/v1/users/me` | yes | Deletes the account and its data for good. |
| GET | `/api/v1/users/me/logins` | yes | The last 50 sign-in attempts. |

### Saves, achievements and versions

| | Path | Signed in | |
|---|---|---|---|
| GET | `/api/v1/achievements/{game}` | yes | Every achievement with its state and, when the save shows it, progress. |
| POST | `/api/v1/achievements/{game}/sync` | yes | Adds the unlocks this device knows of. Existing dates are kept. |
| GET | `/api/v1/game/{game}` | no | The game and its available versions. |
| GET | `/api/v1/game/{game}/stats` | yes | Statistics of all the synced games together. |
| GET | `/api/v1/saves/{game}` | yes | The newest revision, without its content. `head` is null before the first upload. |
| DELETE | `/api/v1/saves/{game}` | yes | Deletes every synced revision. Saves on devices are not touched. |
| GET | `/api/v1/saves/{game}/versions` | yes | Revision history, newest first. The last 50 are kept. |
| POST | `/api/v1/saves/{game}/versions` | yes | Uploads progress made from `base_revision`. Sending the content of the newest revision again succeeds and changes nothing. |
| GET | `/api/v1/saves/{game}/versions/{revision}` | yes | A revision with its files. |
| POST | `/api/v1/saves/{game}/versions/{revision}/restore` | yes | Makes an old revision the newest one again. |

A signed-in player has up to five games in progress. `head`, `versions`, `restore` and the deletion take `?slot=0` to `4`; without it,
0 is used, as launchers up to 1.0.1 do. The deletion without `slot` deletes all of them.

| Method | Path | Session | |
|---|---|---|---|
| GET | `/api/v1/saves/{game}/slots` | yes | The games in progress, each with its newest revision. |

### Friends

| Method | Path | Session | |
|---|---|---|---|
| GET | `/api/v1/friends` | yes | Friends and what they are doing, open requests, blocked players, own settings. |
| POST | `/api/v1/friends/requests` | yes | Asks a player. If that player had already asked, both are friends at once. Needs a confirmed e-mail. |
| POST | `/api/v1/friends/requests/{username}/accept` | yes | Accepts. Needs a confirmed e-mail. |
| DELETE | `/api/v1/friends/requests/{username}` | yes | Declines, or takes back one's own. The other player is not told. |
| DELETE | `/api/v1/friends/by-name/{username}` | yes | Ends a friendship. |
| PUT, DELETE | `/api/v1/friends/blocks/{username}` | yes | Blocks and unblocks. |
| PUT | `/api/v1/friends/settings` | yes | What friends see, and whether requests are accepted. |
| PUT | `/api/v1/presence` | yes | What the player is doing now. Repeat it at least every two minutes while it lasts. |

### Rankings

All under `/api/v1/rankings/{game}`. Boards 0–115 are the game's; 116 is the sum of best scores.

| | Path | Signed in | |
|---|---|---|---|
| GET | `/api/v1/rankings/{game}` | no | Boards and how many players each has. |
| GET | `/api/v1/rankings/{game}/boards/{board}` | optional | A page of a board, plus the reader's own row when signed in. |
| POST | `/api/v1/rankings/{game}/results` | yes | Registers 1 to 20 results. Needs a confirmed e-mail. |
| GET | `/api/v1/rankings/{game}/boards/{board}/friends` | yes | The player and their friends on one board, with their places in the whole board. |
| GET | `/api/v1/rankings/{game}/mine` | yes | Own records and total. |
| GET | `/api/v1/rankings/{game}/mine/history` | yes | Every result sent, with its status. |
| DELETE | `/api/v1/rankings/{game}/mine` | yes | Deletes the results and leaves every board. |
| GET | `/api/v1/rankings/{game}/players/{username}` | no | Another player's records; 404 if progress is private. |
| GET | `/api/v1/admin/results` | yes | Results waiting for a decision. Moderator. |
| POST | `/api/v1/admin/results/{user}/{id}` | yes | Accept or reject one held result. Moderator. |

Examples and validation: [LEADERBOARD_ARCHITECTURE.md](LEADERBOARD_ARCHITECTURE.md), [SECURITY_AND_VALIDATION.md](SECURITY_AND_VALIDATION.md).

### Reviews and comments

| | Path | Signed in | |
|---|---|---|---|
| DELETE | `/api/v1/comments/by-id/{id}` | yes | Removes the caller's comment from view. |
| PATCH | `/api/v1/comments/by-id/{id}` | yes | Edits the caller's comment. |
| POST | `/api/v1/comments/by-id/{id}/flag` | yes | Reports a comment to the moderators. |
| PUT | `/api/v1/comments/by-id/{id}/reaction` | yes | Likes or dislikes a comment, replacing any earlier reaction. |
| DELETE | `/api/v1/comments/by-id/{id}/reaction` | yes | Removes the reaction. |
| GET | `/api/v1/comments/{game}` | optional | Top-level comments. |
| POST | `/api/v1/comments/{game}` | yes | Publishes a comment or a reply. Comments with links wait for a moderator. |
| GET | `/api/v1/comments/{game}/{id}/replies` | optional | Replies, oldest first. |
| GET | `/api/v1/reviews/{game}` | optional | Published reviews. |
| GET | `/api/v1/reviews/{game}/mine` | yes | The caller's review. |
| PUT | `/api/v1/reviews/{game}/mine` | yes | Creates or replaces the caller's review. Needs a confirmed e-mail. |
| DELETE | `/api/v1/reviews/{game}/mine` | yes | Deletes the caller's review. |
| GET | `/api/v1/reviews/{game}/stats` | no | Average and distribution, computed from published reviews. |

### Problem reports

| | Path | Signed in | |
|---|---|---|---|
| GET | `/api/v1/reports` | yes | Reports sent while signed in. |
| POST | `/api/v1/reports` | optional | Sends a problem report. An account is optional; agreeing to the notice is not. Logs are filtered again on arrival. Everything is deleted after 180 days. |
| GET | `/api/v1/reports/{id}` | yes | One of the caller's reports, with everything that was sent. |
| DELETE | `/api/v1/reports/{id}` | yes | Deletes one of the caller's reports and its logs. |
| POST | `/api/v1/reports/{id}/delete` | no | Deletes a report with the code shown when it was sent. |

### Notifications and announcements

| | Path | Signed in | |
|---|---|---|---|
| GET | `/api/v1/announcements` | no | News for everyone, newest first. |
| GET | `/api/v1/notifications` | yes | Notifications, newest first. |
| POST | `/api/v1/notifications/read-all` | yes | Marks everything as read. |
| GET | `/api/v1/notifications/unread-count` | yes | How many are unread. Cheap enough to poll. |
| POST | `/api/v1/notifications/{id}/read` | yes | Marks one as read. |

### Administration

| | Path | Signed in | |
|---|---|---|---|
| POST | `/api/v1/admin/announcements` | yes | Publishes an announcement. Admin. |
| DELETE | `/api/v1/admin/announcements/{id}` | yes | Deletes an announcement. Admin. |
| GET | `/api/v1/admin/audit-log` | yes | Recorded actions, newest first. Admin. |
| GET | `/api/v1/admin/comments` | yes | Comments by status, waiting ones by default. Moderator. |
| PUT | `/api/v1/admin/comments/{id}/status` | yes | Changes a comment's status and settles its flags. Moderator. |
| PUT | `/api/v1/admin/game/{game}/versions` | yes | Publishes, corrects or withdraws a version. Admin. |
| GET | `/api/v1/admin/metrics` | yes | Totals. Moderator. |
| GET | `/api/v1/admin/reports` | yes | Problem reports. Moderator. |
| GET | `/api/v1/admin/reports/{id}` | yes | A report in full; the access is recorded. Moderator. |
| PUT | `/api/v1/admin/reports/{id}/status` | yes | Changes a report's status and tells its author. Moderator. |
| GET | `/api/v1/admin/reports/{report}/attachments/{id}` | yes | A log as text; the access is recorded. Moderator. |
| GET | `/api/v1/admin/reviews` | yes | Reviews in any status. Moderator. |
| PUT | `/api/v1/admin/reviews/{id}/status` | yes | Changes a review's status. Moderator. |
| GET | `/api/v1/admin/users` | yes | Accounts. Admin. |
| POST | `/api/v1/admin/users/{id}/reactivate` | yes | Lifts a suspension. Admin. |
| PUT | `/api/v1/admin/users/{id}/role` | yes | Grants or removes the moderator role. Admin. Administrators can only be created on the server. |
| POST | `/api/v1/admin/users/{id}/suspend` | yes | Suspends an account and signs it out. Admin. |

### Health

| | Path | Signed in | |
|---|---|---|---|
| GET | `/health/live` | no | The process answers. Restart it if this fails. |
| GET | `/health/ready` | no | The database answers and its schema is current. Send no traffic while this fails. |
