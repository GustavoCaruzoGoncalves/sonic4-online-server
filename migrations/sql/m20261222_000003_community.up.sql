CREATE TABLE reviews (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    game_id    uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    stars      smallint NOT NULL CHECK (stars BETWEEN 1 AND 5),
    comment    text CHECK (length(comment) BETWEEN 1 AND 2000),
    status     text NOT NULL DEFAULT 'published' CHECK (status IN ('published', 'in_review', 'hidden', 'removed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, game_id)
);
CREATE INDEX reviews_list_idx ON reviews (game_id, status, created_at DESC);

CREATE TABLE comments (
    id         uuid PRIMARY KEY,
    game_id    uuid NOT NULL REFERENCES games ON DELETE CASCADE,
    parent_id  uuid REFERENCES comments ON DELETE CASCADE,
    user_id    uuid REFERENCES users ON DELETE SET NULL,
    body       text NOT NULL CHECK (length(body) <= 2000),
    body_hash  bytea NOT NULL,
    status     text NOT NULL CHECK (status IN ('published', 'in_review', 'hidden', 'removed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    edited_at  timestamptz
);
CREATE INDEX comments_roots_idx ON comments (game_id, created_at DESC) WHERE parent_id IS NULL;
CREATE INDEX comments_replies_idx ON comments (parent_id, created_at) WHERE parent_id IS NOT NULL;
CREATE INDEX comments_author_idx ON comments (user_id, created_at DESC);
CREATE INDEX comments_queue_idx ON comments (created_at) WHERE status = 'in_review';

CREATE TABLE comment_reactions (
    comment_id uuid NOT NULL REFERENCES comments ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('like', 'dislike')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (comment_id, user_id)
);

CREATE TABLE comment_flags (
    comment_id uuid NOT NULL REFERENCES comments ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    reason     text NOT NULL CHECK (reason IN ('spam', 'abuse', 'malicious_link', 'spoiler', 'other')),
    details    text CHECK (length(details) <= 500),
    created_at timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    PRIMARY KEY (comment_id, user_id)
);

CREATE TABLE moderation_actions (
    id           uuid PRIMARY KEY,
    moderator_id uuid REFERENCES users ON DELETE SET NULL,
    target_kind  text NOT NULL CHECK (target_kind IN ('comment', 'review', 'user')),
    target_id    uuid NOT NULL,
    from_status  text NOT NULL,
    to_status    text NOT NULL,
    reason       text NOT NULL CHECK (length(reason) <= 500),
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX moderation_actions_target_idx ON moderation_actions (target_kind, target_id, created_at DESC);
