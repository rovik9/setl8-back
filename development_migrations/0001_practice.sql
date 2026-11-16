-- Dedicated DEV3000 extension only; never part of source/prototype/P30 migrations.
CREATE TABLE practice_schema(version integer PRIMARY KEY CHECK(version=1),sha256 text NOT NULL);
CREATE TABLE practice_accounts (
 account text PRIMARY KEY REFERENCES accounts(account), wallet text UNIQUE NOT NULL,
 purpose text NOT NULL CHECK(purpose='synthetic_test'), clock bigint NOT NULL,
 replay_step bigint NOT NULL DEFAULT 0, dirty boolean NOT NULL DEFAULT true,
 blocked_reason text, worker_seen_ns numeric NOT NULL DEFAULT 0,
 signing_window_id text, retry_after_ns numeric NOT NULL DEFAULT 0, retry_count integer NOT NULL DEFAULT 0, worker_state text NOT NULL DEFAULT 'ready',
 tape_sha256 text NOT NULL, created_ns numeric NOT NULL
);
CREATE TABLE practice_requests (
 wallet text NOT NULL, operation text NOT NULL, request_id text NOT NULL,
 body_sha256 text NOT NULL, resource_id text NOT NULL,
 PRIMARY KEY(wallet,operation,request_id)
);
CREATE TABLE practice_frames (
 account text NOT NULL REFERENCES practice_accounts(account), step bigint NOT NULL,
 execution_second bigint NOT NULL, sample_input_seq bigint NOT NULL,
 tick_input_seq bigint, drain_input_seq bigint, payload jsonb NOT NULL,
 sha256 text NOT NULL, recorded_ns numeric NOT NULL DEFAULT floor(extract(epoch FROM clock_timestamp())*1000000000), PRIMARY KEY(account,step)
);
CREATE TABLE practice_payouts (
 id text PRIMARY KEY, account text NOT NULL REFERENCES practice_accounts(account),
 wallet text NOT NULL, amount_micro_usd numeric NOT NULL CHECK(amount_micro_usd>0 AND amount_micro_usd<=100000000000),
 created_ns numeric NOT NULL
);
CREATE INDEX practice_payouts_owner ON practice_payouts(wallet,id);
CREATE TABLE practice_payout_events (
 id bigserial PRIMARY KEY, payout_id text NOT NULL REFERENCES practice_payouts(id),
 event text NOT NULL CHECK(event IN ('queued','cancelled')), recorded_ns numeric NOT NULL,
 payload jsonb NOT NULL, sha256 text NOT NULL
);
CREATE UNIQUE INDEX practice_payout_cancel_once ON practice_payout_events(payout_id) WHERE event='cancelled';
CREATE TABLE practice_signing_windows (
 id text PRIMARY KEY, account text NOT NULL REFERENCES practice_accounts(account),
 wallet text NOT NULL, clock bigint NOT NULL, created_ns numeric NOT NULL, expires_ns numeric NOT NULL,
 CHECK(expires_ns=created_ns+45000000000)
);
CREATE TABLE practice_window_consumptions (
 window_id text PRIMARY KEY REFERENCES practice_signing_windows(id),
 nonce bigint NOT NULL, input_seq bigint NOT NULL
);
DO $$ DECLARE tab text; BEGIN
 FOREACH tab IN ARRAY ARRAY['practice_schema','practice_requests','practice_frames','practice_payouts','practice_payout_events','practice_signing_windows','practice_window_consumptions'] LOOP
  EXECUTE format('CREATE TRIGGER practice_immutable BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation()',tab);
 END LOOP;
END $$;
