# Security and validation of results

**The limit first:** the game runs on the player's machine. Without a replay of the inputs, a server cannot prove that a result was played. These checks stop mistakes and simple forgery, not a determined cheater. The launcher tells players this below every ranking.

## Decisions

| Status | Meaning | Ranked | Counts for Contender |
|---|---|---|---|
| `accepted` | Possible and ordinary | yes | yes |
| `unranked` | Played with added moves (Drop Dash, Peel Out) | no | yes |
| `held` | Possible but unusual; waits for a moderator | no | no |
| `rejected` | The game cannot produce it. Not stored | no | no |

| Rejected because | Rule |
|---|---|
| `unknown_stage`, `value_out_of_range`, `time_out_of_range` | Outside the game's limits, or a score that is not a multiple of 10 |
| `score_does_not_add_up` | Base + ring bonus + time bonus is not the score, or an impossible ring bonus |
| `no_super_sonic_here`, `unknown_abilities` | Combinations that do not exist |
| `id_already_used` | The same ID with different content |

| Held because | Rule |
|---|---|
| `too_fast` | An act in under 10 seconds |
| `unusual_score` | Above 5,000,000 |
| `overlapping_acts` | One device finished two acts in less time than they last |

## Protections

- Results need an account with a confirmed e-mail.
- 240 results per 10 minutes per account; 20 per request.
- Results of one account are processed in turns, so parallel requests cannot register twice.
- Position, record and achievement are always computed by the server. Requests with unknown fields are refused.
- Private profiles show only the name on boards; their page answers 404. Suspended accounts leave the boards.
- Stored for each result: device, game version, device time and server time, parts of the score, source and decision. Moderator decisions go to the audit log.
- The library in the game has no secret. Tokens and passwords are never written to a log.
