CREATE TABLE chain_networks (
    network text PRIMARY KEY,
    policy jsonb NOT NULL,
    blocked_reason text
);
CREATE TABLE chain_heads (
    network text NOT NULL REFERENCES chain_networks(network),
    commitment text NOT NULL CHECK(commitment IN ('confirmed','finalized')),
    slot bigint NOT NULL,
    blockhash text NOT NULL,
    PRIMARY KEY(network,commitment)
);
CREATE TABLE chain_blocks (
    network text NOT NULL REFERENCES chain_networks(network),
    slot bigint NOT NULL,
    blockhash text NOT NULL,
    parent_slot bigint NOT NULL,
    previous_blockhash text NOT NULL,
    payload_sha256 text NOT NULL,
    body jsonb NOT NULL,
    evidence jsonb NOT NULL,
    PRIMARY KEY(network,slot,blockhash)
);
CREATE TABLE chain_block_status (
    network text NOT NULL,
    slot bigint NOT NULL,
    blockhash text NOT NULL,
    state text NOT NULL CHECK(state IN ('observed','finalized','orphaned')),
    PRIMARY KEY(network,slot,blockhash),
    FOREIGN KEY(network,slot,blockhash) REFERENCES chain_blocks(network,slot,blockhash)
);
CREATE UNIQUE INDEX one_finalized_block ON chain_block_status(network,slot) WHERE state='finalized';
CREATE TABLE chain_events (
    network text NOT NULL,
    slot bigint NOT NULL,
    blockhash text NOT NULL,
    event_index integer NOT NULL,
    event jsonb NOT NULL,
    PRIMARY KEY(network,slot,blockhash,event_index),
    FOREIGN KEY(network,slot,blockhash) REFERENCES chain_blocks(network,slot,blockhash)
);
CREATE TABLE chain_config_history (
    version_id bigserial PRIMARY KEY,
    network text NOT NULL,
    identity text NOT NULL,
    slot bigint NOT NULL,
    event_index integer NOT NULL,
    wire_hex text NOT NULL,
    UNIQUE(network,slot,event_index,identity)
);
CREATE TABLE chain_account_origins (
    network text NOT NULL,
    account text NOT NULL REFERENCES accounts(account),
    slot bigint NOT NULL,
    event_index integer NOT NULL,
    origin jsonb NOT NULL,
    PRIMARY KEY(network,account)
);
CREATE TABLE chain_deliveries (
    network text NOT NULL,
    slot bigint NOT NULL,
    event_index integer NOT NULL,
    account text NOT NULL REFERENCES accounts(account),
    input_seq bigint NOT NULL,
    PRIMARY KEY(network,slot,event_index,account),
    FOREIGN KEY(account,input_seq) REFERENCES ordered_inputs(account,input_seq)
);
CREATE TABLE chain_reconciliation_evidence (
    evidence_id bigserial PRIMARY KEY,
    network text NOT NULL REFERENCES chain_networks(network),
    reason text NOT NULL,
    details jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER immutable_chain_blocks BEFORE UPDATE OR DELETE ON chain_blocks FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_chain_events BEFORE UPDATE OR DELETE ON chain_events FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_chain_config_history BEFORE UPDATE OR DELETE ON chain_config_history FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_chain_account_origins BEFORE UPDATE OR DELETE ON chain_account_origins FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_chain_deliveries BEFORE UPDATE OR DELETE ON chain_deliveries FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER immutable_chain_reconciliation BEFORE UPDATE OR DELETE ON chain_reconciliation_evidence FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
