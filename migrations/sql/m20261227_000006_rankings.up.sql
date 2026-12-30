-- The game's 116 boards (contracts/src/rankings.rs) and the total, number 116.
CREATE TABLE leaderboards (
    game_id         uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    board           smallint NOT NULL CHECK (board >= 0),
    stage           smallint CHECK (stage BETWEEN 0 AND 23),
    metric          text NOT NULL CHECK (metric IN ('time', 'score')),
    form            text NOT NULL CHECK (form IN ('any', 'sonic', 'super')),
    lower_is_better boolean NOT NULL,
    PRIMARY KEY (game_id, board)
);
INSERT INTO leaderboards (game_id, board, stage, metric, form, lower_is_better)
SELECT g.id, b, b / 6, CASE WHEN b % 6 < 3 THEN 'time' ELSE 'score' END,
       (ARRAY['any', 'sonic', 'super'])[b % 3 + 1], b % 6 < 3
FROM games g, generate_series(0, 101) b WHERE g.slug = 'sonic4-ep1'
UNION ALL
SELECT g.id, b, 17 + (b - 102) / 2, CASE WHEN b % 2 = 0 THEN 'time' ELSE 'score' END, 'any', false
FROM games g, generate_series(102, 115) b WHERE g.slug = 'sonic4-ep1'
UNION ALL
SELECT g.id, 116, NULL, 'score', 'any', false FROM games g WHERE g.slug = 'sonic4-ep1';

-- Every result a player sent: history, audit trail and the source the entries are made from.
CREATE TABLE score_submissions (
    user_id       uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    id            uuid NOT NULL, -- made by the client, so a repeated request is recognised
    game_id       uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    stage         smallint NOT NULL CHECK (stage BETWEEN 0 AND 23),
    metric        text NOT NULL CHECK (metric IN ('time', 'score')),
    value         integer NOT NULL CHECK (value >= 0),
    super_sonic   boolean NOT NULL,
    time_frames   integer CHECK (time_frames > 0),
    ring_bonus    integer CHECK (ring_bonus >= 0),
    time_bonus    integer CHECK (time_bonus >= 0),
    abilities     smallint NOT NULL DEFAULT 0 CHECK (abilities BETWEEN 0 AND 3),
    tag           smallint NOT NULL DEFAULT 0 CHECK (tag BETWEEN 0 AND 255),
    source        text NOT NULL CHECK (source IN ('act_result', 'ranking_upload')),
    status        text NOT NULL CHECK (status IN ('accepted', 'unranked', 'held', 'rejected')),
    reason        text,
    personal_best boolean NOT NULL DEFAULT false,
    world_record  boolean NOT NULL DEFAULT false,
    device_id     uuid REFERENCES devices ON DELETE SET NULL,
    game_version  text NOT NULL DEFAULT '' CHECK (length(game_version) <= 40),
    achieved_at   timestamptz NOT NULL, -- device clock, for display
    received_at   timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (user_id, id)
);
CREATE INDEX score_submissions_history_idx ON score_submissions (user_id, game_id, received_at DESC);
CREATE INDEX score_submissions_stage_idx ON score_submissions (user_id, game_id, stage, metric, value);
CREATE INDEX score_submissions_held_idx ON score_submissions (received_at) WHERE status = 'held';

-- The best result of each player on each board. Can be rebuilt from score_submissions.
CREATE TABLE leaderboard_entries (
    game_id       uuid NOT NULL,
    board         smallint NOT NULL,
    user_id       uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    value         bigint NOT NULL CHECK (value >= 0),
    sort_key      bigint NOT NULL, -- value, negated where more is better: one index serves all
    super_sonic   boolean NOT NULL,
    tag           smallint NOT NULL DEFAULT 0,
    submission_id uuid, -- null for the total
    achieved_at   timestamptz NOT NULL,
    received_at   timestamptz NOT NULL, -- server clock; the first to reach a value stays ahead
    PRIMARY KEY (game_id, board, user_id),
    FOREIGN KEY (game_id, board) REFERENCES leaderboards ON DELETE CASCADE,
    FOREIGN KEY (user_id, submission_id) REFERENCES score_submissions (user_id, id) ON DELETE CASCADE
);
CREATE INDEX leaderboard_entries_order_idx ON leaderboard_entries (game_id, board, sort_key, received_at, user_id);
CREATE INDEX leaderboard_entries_user_idx ON leaderboard_entries (user_id, game_id);

-- "Contender" is earned by registering results here, so the server can vouch for it.
ALTER TABLE user_achievements DROP CONSTRAINT user_achievements_evidence_check;
ALTER TABLE user_achievements ADD CONSTRAINT user_achievements_evidence_check
    CHECK (evidence IN ('client_reported', 'save_corroborated', 'server_verified'));
