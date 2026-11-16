CREATE TABLE chain_scan_pages (
    page_id bigserial PRIMARY KEY,
    network text NOT NULL REFERENCES chain_networks(network),
    commitment text NOT NULL CHECK(commitment IN ('confirmed','finalized')),
    from_slot bigint NOT NULL,
    through_slot bigint NOT NULL,
    slots jsonb NOT NULL,
    evidence jsonb NOT NULL
);
CREATE TRIGGER immutable_chain_scan_pages BEFORE UPDATE OR DELETE ON chain_scan_pages FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
