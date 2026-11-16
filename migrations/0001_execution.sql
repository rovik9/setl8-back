CREATE TABLE accounts (
    account text PRIMARY KEY CHECK (account ~ '^[0-9a-f]{64}$'),
    initial_config jsonb NOT NULL,
    config_sha256 text NOT NULL CHECK (length(config_sha256) = 64),
    next_input bigint NOT NULL DEFAULT 1 CHECK (next_input > 0),
    processed_input bigint NOT NULL DEFAULT 0 CHECK (processed_input >= 0),
    view jsonb,
    lease_holder text,
    lease_epoch bigint NOT NULL DEFAULT 0 CHECK (lease_epoch >= 0),
    lease_until timestamptz,
    worker_error text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (processed_input < next_input)
);
CREATE TABLE ordered_inputs (
    account text NOT NULL REFERENCES accounts(account),
    input_seq bigint NOT NULL CHECK (input_seq > 0),
    request_key text NOT NULL CHECK (length(request_key) BETWEEN 1 AND 200),
    input jsonb NOT NULL,
    input_sha256 text NOT NULL CHECK (length(input_sha256) = 64),
    received_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (account, input_seq),
    UNIQUE (account, request_key)
);
CREATE TABLE processing_results (
    account text NOT NULL,
    input_seq bigint NOT NULL,
    result jsonb NOT NULL,
    result_sha256 text NOT NULL,
    committed_epoch bigint NOT NULL,
    PRIMARY KEY (account, input_seq),
    FOREIGN KEY (account, input_seq) REFERENCES ordered_inputs(account, input_seq)
);
CREATE TABLE intent_status (
    account text NOT NULL,
    input_seq bigint NOT NULL,
    nonce bigint NOT NULL CHECK (nonce BETWEEN 1 AND 4294967295),
    state text NOT NULL CHECK (state IN ('received','evaluator_accepted','refused','executed','chain_finalized')),
    reason text,
    PRIMARY KEY (account, nonce),
    FOREIGN KEY (account, input_seq) REFERENCES ordered_inputs(account, input_seq)
);
CREATE TABLE journal_work (
    work_id bigserial PRIMARY KEY,
    account text NOT NULL,
    input_seq bigint NOT NULL,
    journal_seq text NOT NULL,
    journal_hash text NOT NULL,
    payload jsonb NOT NULL,
    publication_state text NOT NULL DEFAULT 'pending' CHECK (publication_state IN ('pending','prepared','submitted','finalized','quarantined')),
    UNIQUE (account, journal_seq),
    FOREIGN KEY (account, input_seq) REFERENCES processing_results(account, input_seq)
);
CREATE TABLE outbox (
    outbox_id bigserial PRIMARY KEY,
    account text NOT NULL,
    input_seq bigint NOT NULL,
    topic text NOT NULL,
    payload jsonb NOT NULL,
    delivered_at timestamptz,
    UNIQUE(account, input_seq, topic),
    FOREIGN KEY (account, input_seq) REFERENCES ordered_inputs(account, input_seq)
);
CREATE INDEX outbox_pending ON outbox(outbox_id) WHERE delivered_at IS NULL;
CREATE TABLE publication_attempts (
    attempt_id bigserial PRIMARY KEY,
    work_id bigint NOT NULL REFERENCES journal_work(work_id),
    lease_epoch bigint NOT NULL,
    message bytea NOT NULL,
    message_sha256 text NOT NULL,
    -- Blockhash validity, lookup snapshots and policy profile are preserved together.
    context jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE(work_id, message_sha256)
);
CREATE FUNCTION forbid_history_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'immutable execution history'; END $$;
CREATE TRIGGER immutable_inputs BEFORE UPDATE OR DELETE ON ordered_inputs FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_results BEFORE UPDATE OR DELETE ON processing_results FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_attempts BEFORE UPDATE OR DELETE ON publication_attempts FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE FUNCTION protect_account_origin() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.account <> OLD.account OR NEW.initial_config <> OLD.initial_config OR NEW.config_sha256 <> OLD.config_sha256 THEN
        RAISE EXCEPTION 'immutable account origin';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_origin BEFORE UPDATE ON accounts FOR EACH ROW EXECUTE FUNCTION protect_account_origin();
