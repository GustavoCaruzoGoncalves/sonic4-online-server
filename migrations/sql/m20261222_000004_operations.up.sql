CREATE TABLE reports (
    id                 uuid PRIMARY KEY,
    user_id            uuid REFERENCES users ON DELETE SET NULL,
    install_id         uuid NOT NULL,
    title              text NOT NULL CHECK (length(title) BETWEEN 3 AND 120),
    description        text NOT NULL CHECK (length(description) BETWEEN 10 AND 5000),
    category           text NOT NULL,
    severity           text NOT NULL CHECK (severity IN ('low', 'medium', 'high', 'critical')),
    status             text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'triaged', 'in_progress', 'resolved', 'closed')),
    platform           text NOT NULL CHECK (platform IN ('windows', 'linux', 'android')),
    os_version         text NOT NULL,
    arch               text NOT NULL,
    game_version       text NOT NULL,
    launcher_version   text NOT NULL,
    -- Differs per platform: SoC and Vulkan extensions on Android, distribution on Linux, build on Windows.
    details            jsonb NOT NULL CHECK (jsonb_typeof(details) = 'object'),
    policy_version     integer NOT NULL,
    consented_at       timestamptz NOT NULL,
    deletion_code_hash bytea NOT NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    expires_at         timestamptz NOT NULL
);
CREATE INDEX reports_triage_idx ON reports (status, created_at DESC);
CREATE INDEX reports_user_idx ON reports (user_id, created_at DESC);
CREATE INDEX reports_expiry_idx ON reports (expires_at);

-- The content is in file storage under storage_key.
CREATE TABLE report_attachments (
    id          uuid PRIMARY KEY,
    report_id   uuid NOT NULL REFERENCES reports ON DELETE CASCADE,
    name        text NOT NULL CHECK (name ~ '^[A-Za-z0-9._-]{1,64}$'),
    size        bigint NOT NULL CHECK (size >= 0),
    storage_key text NOT NULL UNIQUE
);
CREATE INDEX report_attachments_report_idx ON report_attachments (report_id);

CREATE TABLE notifications (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    kind       text NOT NULL,
    title      text NOT NULL,
    body       text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    read_at    timestamptz
);
CREATE INDEX notifications_user_idx ON notifications (user_id, created_at DESC);
CREATE INDEX notifications_unread_idx ON notifications (user_id) WHERE read_at IS NULL;

CREATE TABLE announcements (
    id           uuid PRIMARY KEY,
    author_id    uuid REFERENCES users ON DELETE SET NULL,
    kind         text NOT NULL CHECK (kind IN ('news', 'game_update', 'launcher_update', 'maintenance', 'community')),
    title        text NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
    body         text NOT NULL CHECK (length(body) BETWEEN 1 AND 5000),
    published_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX announcements_list_idx ON announcements (published_at DESC);

-- Append-only from the application's point of view.
CREATE TABLE audit_logs (
    id         uuid PRIMARY KEY,
    actor_id   uuid REFERENCES users ON DELETE SET NULL,
    action     text NOT NULL,
    target     text NOT NULL,
    detail     text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_logs_time_idx ON audit_logs (created_at DESC);
