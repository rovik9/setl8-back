-- A finalized origin can attach to an already registered local account without
-- changing accounts itself. Include that immutable evidence in the same durable
-- read boundary used by AccountOverview.chain_origins.
CREATE TRIGGER origin_read_changed AFTER INSERT ON chain_account_origins
FOR EACH ROW EXECUTE FUNCTION record_account_read_update();
