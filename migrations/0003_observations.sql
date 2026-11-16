CREATE TABLE raw_blobs (
    sha256 text PRIMARY KEY CHECK(length(sha256)=64),
    body bytea NOT NULL CHECK(octet_length(body)<=8388608)
);
CREATE TABLE observation_streams (
    stream text PRIMARY KEY,
    kind text NOT NULL,
    policy jsonb NOT NULL,
    next_seq bigint NOT NULL DEFAULT 1,
    normalized_through bigint NOT NULL DEFAULT 0,
    generation bigint NOT NULL DEFAULT 0,
    CHECK (normalized_through < next_seq)
);
CREATE TABLE raw_observations (
    stream text NOT NULL REFERENCES observation_streams(stream),
    capture_seq bigint NOT NULL,
    request_key text NOT NULL,
    envelope jsonb NOT NULL,
    envelope_sha256 text NOT NULL,
    body_sha256 text NOT NULL REFERENCES raw_blobs(sha256),
    PRIMARY KEY(stream,capture_seq),
    UNIQUE(stream,request_key)
);
CREATE TABLE normalization_results (
    stream text NOT NULL,
    capture_seq bigint NOT NULL,
    result jsonb NOT NULL,
    PRIMARY KEY(stream,capture_seq),
    FOREIGN KEY(stream,capture_seq) REFERENCES raw_observations(stream,capture_seq)
);
CREATE TABLE market_samples (
    sample_id bigserial PRIMARY KEY,
    stream text NOT NULL,
    capture_seq bigint NOT NULL,
    market integer NOT NULL,
    semantic_key text NOT NULL,
    normalized jsonb NOT NULL,
    UNIQUE(stream,market,semantic_key),
    FOREIGN KEY(stream,capture_seq) REFERENCES normalization_results(stream,capture_seq)
);
CREATE TABLE market_delivery (
    account text PRIMARY KEY REFERENCES accounts(account),
    stream text NOT NULL REFERENCES observation_streams(stream),
    last_capture bigint NOT NULL DEFAULT 0,
    source_second bigint NOT NULL,
    per_market jsonb NOT NULL DEFAULT '{}',
    mode text NOT NULL CHECK(mode IN ('record_only','fail_closed')),
    blocked_reason text,
    origin_sha256 text NOT NULL
);
CREATE TABLE observation_deliveries (
    account text NOT NULL REFERENCES accounts(account),
    evidence_key text NOT NULL,
    input_seq bigint,
    decision jsonb NOT NULL,
    PRIMARY KEY(account,evidence_key),
    FOREIGN KEY(account,input_seq) REFERENCES ordered_inputs(account,input_seq)
);
CREATE TRIGGER immutable_raw_blobs BEFORE UPDATE OR DELETE ON raw_blobs FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_raw_observations BEFORE UPDATE OR DELETE ON raw_observations FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_normalization BEFORE UPDATE OR DELETE ON normalization_results FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_market_samples BEFORE UPDATE OR DELETE ON market_samples FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_observation_deliveries BEFORE UPDATE OR DELETE ON observation_deliveries FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
