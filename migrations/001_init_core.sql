CREATE EXTENSION IF NOT EXISTS pgcrypto;

CREATE TABLE api_tokens (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    label        TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    is_admin     BOOLEAN NOT NULL DEFAULT FALSE,
    webhook_url  TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_used_at TIMESTAMPTZ,
    expires_at   TIMESTAMPTZ
);

CREATE TABLE sim_cards (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    port          TEXT NOT NULL UNIQUE,
    iccid         TEXT,
    phone_number  TEXT,
    operator      TEXT,
    state         TEXT NOT NULL DEFAULT 'Idle',
    signal        INT,
    registered_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE sms_messages (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    sim_id       UUID NOT NULL REFERENCES sim_cards(id),
    direction    TEXT NOT NULL CHECK (direction IN ('Inbound', 'Outbound')),
    remote       TEXT NOT NULL,
    body         TEXT NOT NULL,
    pdu_raw      TEXT,
    status       TEXT NOT NULL,    -- Received | Sent | Failed | Pending
    error        TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    delivered_at TIMESTAMPTZ
);

CREATE TABLE call_logs (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    sim_id        UUID NOT NULL REFERENCES sim_cards(id),
    direction     TEXT NOT NULL CHECK (direction IN ('Inbound', 'Outbound')),
    remote        TEXT NOT NULL,
    state         TEXT NOT NULL,   -- Dialing | Ringing | Active | Ended | Failed
    started_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    answered_at   TIMESTAMPTZ,
    ended_at      TIMESTAMPTZ,
    duration_secs INT,
    error         TEXT
);
