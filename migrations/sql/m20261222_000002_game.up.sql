-- Saves, achievements, reviews and comments all point at a game, so another edition is a new row.
CREATE TABLE games (
    id         uuid PRIMARY KEY,
    slug       text NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9-]{1,40}$'),
    title      text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO games (id, slug, title)
VALUES ('50a1c400-0000-4000-8000-000000000001', 'sonic4-ep1', 'Sonic the Hedgehog 4: Episode I');

CREATE TABLE game_versions (
    id          uuid PRIMARY KEY,
    game_id     uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    version     text NOT NULL CHECK (length(version) BETWEEN 1 AND 40),
    platform    text NOT NULL CHECK (platform IN ('windows', 'linux', 'android')),
    notes       text NOT NULL DEFAULT '',
    available   boolean NOT NULL DEFAULT true,
    released_at timestamptz NOT NULL,
    UNIQUE (game_id, platform, version)
);
CREATE INDEX game_versions_list_idx ON game_versions (game_id, released_at DESC);

-- The head of each player's save. Its row lock serialises uploads.
CREATE TABLE saves (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    game_id       uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    head_revision bigint NOT NULL DEFAULT 0 CHECK (head_revision >= 0),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, game_id)
);

-- A save is 608 bytes plus a 2.7 KB PARAM.SFO, so bytea is simpler and safer than files here.
CREATE TABLE save_versions (
    id        uuid PRIMARY KEY,
    save_id   uuid NOT NULL REFERENCES saves ON DELETE CASCADE,
    revision  bigint NOT NULL CHECK (revision > 0),
    based_on  bigint,
    source    text NOT NULL CHECK (source IN ('upload', 'restore', 'conflict_resolution')),
    device_id uuid REFERENCES devices ON DELETE SET NULL,
    sha256    bytea NOT NULL CHECK (length(sha256) = 32),
    sdata     bytea NOT NULL CHECK (length(sdata) = 608),
    param_sfo bytea CHECK (length(param_sfo) <= 8192),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (save_id, revision)
);

-- IDs and grades only; names and icons belong to the player's own TROPHY.TRP.
CREATE TABLE achievement_definitions (
    game_id   uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    trophy_id integer NOT NULL CHECK (trophy_id >= 0),
    grade     text NOT NULL CHECK (grade IN ('bronze', 'silver', 'gold', 'platinum')),
    PRIMARY KEY (game_id, trophy_id)
);

CREATE TABLE user_achievements (
    user_id     uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    game_id     uuid NOT NULL,
    trophy_id   integer NOT NULL,
    unlocked_at timestamptz NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    device_id   uuid REFERENCES devices ON DELETE SET NULL,
    evidence    text NOT NULL CHECK (evidence IN ('client_reported', 'save_corroborated')),
    PRIMARY KEY (user_id, game_id, trophy_id),
    FOREIGN KEY (game_id, trophy_id) REFERENCES achievement_definitions ON DELETE CASCADE
);
