CREATE TABLE users (
    id               uuid PRIMARY KEY,
    username         text NOT NULL CHECK (username ~ '^[A-Za-z0-9_-]{3,20}$'),
    email            text NOT NULL CHECK (email = lower(email) AND length(email) <= 254),
    email_verified   boolean NOT NULL DEFAULT false,
    password_hash    text NOT NULL,
    role             text NOT NULL DEFAULT 'user' CHECK (role IN ('user', 'moderator', 'admin')),
    status           text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    suspended_reason text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_key ON users (lower(username));
CREATE UNIQUE INDEX users_email_key ON users (email);
CREATE INDEX users_created_idx ON users (created_at DESC, id);

CREATE TABLE user_profiles (
    user_id           uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    display_name      text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 32),
    bio               text NOT NULL DEFAULT '' CHECK (length(bio) <= 500),
    visibility        text NOT NULL DEFAULT 'public' CHECK (visibility IN ('public', 'private')),
    show_achievements boolean NOT NULL DEFAULT true,
    show_progress     boolean NOT NULL DEFAULT true,
    updated_at        timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE devices (
    id               uuid PRIMARY KEY,
    user_id          uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    install_id       uuid NOT NULL,
    name             text NOT NULL CHECK (length(name) BETWEEN 1 AND 40),
    platform         text NOT NULL CHECK (platform IN ('windows', 'linux', 'android')),
    launcher_version text NOT NULL CHECK (length(launcher_version) <= 40),
    linked_at        timestamptz NOT NULL DEFAULT now(),
    last_seen_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, install_id)
);

-- One row per sign-in. The access token is short-lived and stored only as a SHA-256.
CREATE TABLE sessions (
    id                uuid PRIMARY KEY,
    user_id           uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    device_id         uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    access_token_hash bytea NOT NULL UNIQUE CHECK (length(access_token_hash) = 32),
    access_expires_at timestamptz NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    last_seen_at      timestamptz NOT NULL DEFAULT now(),
    revoked_at        timestamptz
);
CREATE INDEX sessions_user_idx ON sessions (user_id) WHERE revoked_at IS NULL;
CREATE INDEX sessions_device_idx ON sessions (device_id) WHERE revoked_at IS NULL;

-- Every refresh token ever issued to a session. Using one twice revokes the session.
CREATE TABLE refresh_tokens (
    id         uuid PRIMARY KEY,
    session_id uuid NOT NULL REFERENCES sessions ON DELETE CASCADE,
    token_hash bytea NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    used_at    timestamptz
);
CREATE INDEX refresh_tokens_session_idx ON refresh_tokens (session_id);
CREATE INDEX refresh_tokens_expiry_idx ON refresh_tokens (expires_at);

-- Codes sent by e-mail. One live code per user and purpose.
CREATE TABLE email_codes (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    purpose    text NOT NULL CHECK (purpose IN ('verify_email', 'reset_password', 'change_email')),
    code_hash  bytea NOT NULL CHECK (length(code_hash) = 32),
    new_email  text CHECK ((purpose = 'change_email') = (new_email IS NOT NULL)),
    attempts   integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    UNIQUE (user_id, purpose)
);

-- Access history, and the source for the failed sign-in limit.
CREATE TABLE login_events (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    success     boolean NOT NULL,
    platform    text,
    device_name text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX login_events_user_idx ON login_events (user_id, created_at DESC);
