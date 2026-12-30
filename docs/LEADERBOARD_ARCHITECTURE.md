# Leaderboards: architecture

## Where the boards come from

They are the game's own. Sonic 4 Episode I numbers its boards like this, and the server keeps the numbers:

| Boards | Formula | Meaning |
|---|---|---|
| 0–101 | `6 × stage + 3 × metric + form` | 17 acts; metric 0 time, 1 score; form 0 any, 1 Sonic, 2 Super Sonic |
| 102–115 | `102 + 2 × (stage − 17) + metric` | 7 special stages |
| 116 | added by us | Sum of each player's best act and stage scores |

Stages 0–16 are the acts in the game's order (four zones of three acts and a boss, then E.G.G. Station) and 17–23 are the special stages.

| Metric | Unit | Better |
|---|---|---|
| Act time | frames, 60 per second | lower |
| Special stage time | frames left on the clock | higher |
| Score | points, always a multiple of 10 | higher |

The game writes a time as `1'02"57`: the last two digits are `frame × 100 ÷ 59`, rounded down. `format_time` does the same, so the launcher and the game show the same text.

## Tables

Migration `m20261227_000006_rankings` (up and down).

| Table | Holds |
|---|---|
| `leaderboards` | The 117 boards of a game |
| `score_submissions` | Every result received: history and audit trail |
| `leaderboard_entries` | The best result of each player on each board. Can be rebuilt from the submissions |

The names in the request map like this: *PersonalRecords* are the rows of `leaderboard_entries`; *RankingHistory* is `score_submissions` with its `personal_best` and `world_record` marks; *AchievementEvents* is the existing `user_achievements` plus `audit_logs`. No duplicate tables were made.

`sort_key` is the value, negated where more is better, so one index orders all boards. Ties share a rank, and whoever reached the value first (server clock) is listed first.

## Endpoints

All under `/api/v1/rankings/sonic4-ep1`. The machine-readable contract is OpenAPI (`sonic4-online-server openapi`).

| Request | Account | Does |
|---|---|---|
| `GET /` | no | Boards and how many players each has |
| `GET /boards/{board}?start&count` | optional | A page of a board, plus the reader's own row |
| `POST /results` | confirmed e-mail | Registers 1 to 20 results |
| `GET /mine` | yes | Own records and total |
| `GET /mine/history?page&per_page` | yes | Every result sent, with its status |
| `DELETE /mine` | yes | Deletes the results and leaves every board |
| `GET /players/{username}` | no | Another player's records; 404 if private |
| `GET /admin/results?status` | moderator | Results waiting for a decision |
| `POST /admin/results/{user}/{id}` | moderator | Accept or reject one |

The last two are under `/api/v1`.

### Example

```json
POST /api/v1/rankings/sonic4-ep1/results
{ "results": [ {
  "id": "aa46f2ea-8cda-4529-877a-cdfdf1fd8b70", "source": "act_result",
  "stage": 0, "metric": "score", "value": 58700, "super_sonic": false, "time_frames": 3715,
  "parts": { "base": 2600, "ring_bonus": 6100, "time_bonus": 50000 },
  "abilities": 0, "tag": 2, "achieved_at": 1798425371816, "game_version": "0.9.0-beta.3"
} ] }

200
{ "results": [ { "id": "aa46f2ea-…", "status": "accepted", "reason": null, "duplicate": false,
                 "personal_best": true, "world_record": true, "rank": 1 } ],
  "unlocked": [] }
```

`status` and `reason` are explained in [SECURITY_AND_VALIDATION.md](SECURITY_AND_VALIDATION.md). Errors use the platform's usual body, `{"code", "message", "fields"}`.

## Messages to the player

A notification is sent when somebody overtakes the previous leader of a stage. Being first on an empty board is marked as a record but sends nothing; otherwise one early player would get dozens of messages.
