CREATE TABLE trace_spans (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    trace_id       TEXT NOT NULL,
    span_id        TEXT NOT NULL UNIQUE,
    parent_span_id TEXT,
    name           TEXT NOT NULL,
    level          TEXT NOT NULL,
    target         TEXT NOT NULL,
    status         TEXT NOT NULL DEFAULT 'Started',  -- Started | Ok | Error
    error_message  TEXT,
    started_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ended_at       TIMESTAMPTZ,
    duration_ms    BIGINT,

    sim_id         UUID REFERENCES sim_cards(id),
    token_id       UUID REFERENCES api_tokens(id),
    http_method    TEXT,
    http_path      TEXT,
    http_status    INT,
    client_ip      TEXT,
    at_command     TEXT,
    at_response    TEXT,
    modem_port     TEXT,
    call_id        UUID REFERENCES call_logs(id),
    sms_id         UUID REFERENCES sms_messages(id)
);

CREATE TABLE trace_events (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    span_id     TEXT REFERENCES trace_spans(span_id),
    trace_id    TEXT NOT NULL,
    level       TEXT NOT NULL,
    target      TEXT NOT NULL,
    message     TEXT NOT NULL,
    fields      JSONB,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_trace_spans_trace_id    ON trace_spans(trace_id);
CREATE INDEX idx_trace_spans_started_at  ON trace_spans(started_at DESC);
CREATE INDEX idx_trace_spans_sim_id      ON trace_spans(sim_id);
CREATE INDEX idx_trace_spans_token_id    ON trace_spans(token_id);
CREATE INDEX idx_trace_spans_name        ON trace_spans(name);
CREATE INDEX idx_trace_spans_status      ON trace_spans(status);
CREATE INDEX idx_trace_events_span_id    ON trace_events(span_id);
CREATE INDEX idx_trace_events_occurred_at ON trace_events(occurred_at DESC);
CREATE INDEX idx_trace_events_level      ON trace_events(level);
