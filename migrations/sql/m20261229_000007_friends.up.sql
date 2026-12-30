-- One row for each pair. Pending until accepted_at is set.
CREATE TABLE friendships (
    requester_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    addressee_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    created_at   timestamptz NOT NULL DEFAULT now(),
    accepted_at  timestamptz,
    PRIMARY KEY (requester_id, addressee_id),
    CHECK (requester_id <> addressee_id)
);
CREATE UNIQUE INDEX friendships_pair_key
    ON friendships (least(requester_id, addressee_id), greatest(requester_id, addressee_id));
CREATE INDEX friendships_addressee_idx ON friendships (addressee_id);

CREATE TABLE friend_blocks (
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    blocked_id uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, blocked_id),
    CHECK (user_id <> blocked_id)
);
CREATE INDEX friend_blocks_blocked_idx ON friend_blocks (blocked_id);

-- No row: the defaults.
CREATE TABLE friend_settings (
    user_id        uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    show_status    boolean NOT NULL DEFAULT true,
    show_stage     boolean NOT NULL DEFAULT true,
    show_time      boolean NOT NULL DEFAULT true,
    show_last_seen boolean NOT NULL DEFAULT true,
    allow_requests boolean NOT NULL DEFAULT true,
    updated_at     timestamptz NOT NULL DEFAULT now()
);

-- Only what a player is doing now: each change replaces the last one, and there is no history.
CREATE TABLE presence (
    user_id   uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    device_id uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    activity  text NOT NULL CHECK (activity IN ('launcher', 'menu', 'stage')),
    stage     smallint CHECK (stage BETWEEN 0 AND 23),
    since     timestamptz NOT NULL,
    seen_at   timestamptz NOT NULL,
    CHECK ((activity = 'stage') = (stage IS NOT NULL))
);
