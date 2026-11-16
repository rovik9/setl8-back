CREATE TABLE chain_scan_cursors (
    network text NOT NULL REFERENCES chain_networks(network),
    commitment text NOT NULL CHECK(commitment IN ('confirmed','finalized')),
    through_slot bigint NOT NULL CHECK(through_slot>=0),
    PRIMARY KEY(network,commitment)
);
CREATE FUNCTION protect_observation_policy() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.stream<>OLD.stream OR NEW.kind<>OLD.kind OR NEW.policy<>OLD.policy THEN RAISE EXCEPTION 'immutable observation policy'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_observation_policy BEFORE UPDATE ON observation_streams FOR EACH ROW EXECUTE FUNCTION protect_observation_policy();
CREATE FUNCTION protect_chain_policy() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.network<>OLD.network OR NEW.policy<>OLD.policy THEN RAISE EXCEPTION 'immutable chain trust policy'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_chain_policy BEFORE UPDATE ON chain_networks FOR EACH ROW EXECUTE FUNCTION protect_chain_policy();
