-- Additive authentication and durable dashboard invalidations. No evaluator input.
CREATE TABLE auth_challenges (
    challenge_id text PRIMARY KEY CHECK(length(challenge_id)=64),
    wallet text NOT NULL CHECK(length(wallet)=64),
    browser_sha256 text NOT NULL,
    audience text NOT NULL,
    message text NOT NULL CHECK(octet_length(message)<2048),
    issued_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    consumed_at timestamptz
);
CREATE INDEX auth_challenge_expiry ON auth_challenges(expires_at);
CREATE TABLE auth_sessions (
    token_sha256 text PRIMARY KEY CHECK(length(token_sha256)=64),
    wallet text NOT NULL CHECK(length(wallet)=64),
    audience text NOT NULL,
    issued_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz
);
CREATE INDEX auth_session_wallet ON auth_sessions(wallet);
CREATE TABLE auth_rate_limits (
    scope text PRIMARY KEY,
    bucket bigint NOT NULL,
    attempts integer NOT NULL
);
CREATE INDEX accounts_owner_read ON accounts ((initial_config->'params'->>'trader'), account);
CREATE INDEX market_samples_recent_read ON market_samples(stream,market,capture_seq DESC,sample_id DESC);

-- A locked singleton, rather than a sequence, serializes revision assignment
-- until transaction commit. A later visible revision cannot overtake a pending
-- lower revision. Revision rows and the changed state commit together.
CREATE TABLE read_revision_clock (
    singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
    feed_id text NOT NULL DEFAULT gen_random_uuid()::text,
    revision bigint NOT NULL DEFAULT 0,
    floor_revision bigint NOT NULL DEFAULT 0
);
INSERT INTO read_revision_clock(singleton) VALUES(true);
CREATE TABLE account_read_updates (
    revision bigint PRIMARY KEY,
    account text NOT NULL REFERENCES accounts(account),
    kind text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX account_read_updates_catchup ON account_read_updates(account,revision);
CREATE FUNCTION record_account_read_update() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE a text; r bigint;
BEGIN
    IF TG_TABLE_NAME='publication_attempts' THEN
        SELECT account INTO a FROM journal_work WHERE work_id=NEW.work_id;
    ELSE a := NEW.account;
    END IF;
    UPDATE read_revision_clock SET revision=revision+1 WHERE singleton RETURNING revision INTO r;
    INSERT INTO account_read_updates(revision,account,kind) VALUES(r,a,TG_TABLE_NAME);
    RETURN NEW;
END $$;
CREATE TRIGGER account_read_changed AFTER INSERT OR UPDATE ON accounts FOR EACH ROW EXECUTE FUNCTION record_account_read_update();
CREATE TRIGGER intent_read_changed AFTER INSERT OR UPDATE ON intent_status FOR EACH ROW EXECUTE FUNCTION record_account_read_update();
CREATE TRIGGER journal_read_changed AFTER INSERT OR UPDATE ON journal_work FOR EACH ROW EXECUTE FUNCTION record_account_read_update();
CREATE TRIGGER publication_read_changed AFTER INSERT ON publication_attempts FOR EACH ROW EXECUTE FUNCTION record_account_read_update();
CREATE TRIGGER immutable_read_updates BEFORE UPDATE OR DELETE ON account_read_updates FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
