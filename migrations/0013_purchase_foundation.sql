-- Additive purchase bookkeeping only. No source data rewrites or runtime registration.
CREATE TABLE purchase_clock (
 singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
 lineage text NOT NULL DEFAULT gen_random_uuid()::text,
 created_ns numeric NOT NULL DEFAULT floor(extract(epoch FROM clock_timestamp())*1000000000),
 revision bigint NOT NULL DEFAULT 0 CHECK(revision>=0)
);
INSERT INTO purchase_clock(singleton) VALUES(true);
CREATE TABLE purchase_records (
 kind text NOT NULL CHECK(kind IN ('quote','attempt')),
 id text PRIMARY KEY CHECK(id ~ '^[0-9a-f]{64}$'),
 wallet text NOT NULL CHECK(wallet ~ '^[0-9a-f]{64}$'),
 deployment text NOT NULL,
 payload jsonb NOT NULL CHECK(octet_length(payload::text)<=32768),
 sha256 text NOT NULL
);
CREATE INDEX purchase_records_owner ON purchase_records(wallet,deployment,kind,id);
CREATE TABLE purchase_requests (
 wallet text NOT NULL, deployment text NOT NULL, operation text NOT NULL,
 request_id text NOT NULL CHECK(request_id ~ '^[0-9a-f]{64}$'),
 request_sha256 text NOT NULL, resource_id text NOT NULL,
 PRIMARY KEY(wallet,deployment,operation,request_id)
);
CREATE TABLE purchase_signatures (
 deployment text NOT NULL, signature text NOT NULL,
 wallet text NOT NULL, context_sha256 text NOT NULL,
 purchase_id text NOT NULL REFERENCES purchase_records(id),
 PRIMARY KEY(deployment,signature)
);
CREATE TABLE purchase_attempt_links (
 attempt_id text PRIMARY KEY REFERENCES purchase_records(id),
 canonical_id text NOT NULL REFERENCES purchase_records(id)
);
CREATE TABLE purchase_versions (
 revision bigint PRIMARY KEY,
 recorded_ns numeric NOT NULL DEFAULT floor(extract(epoch FROM clock_timestamp())*1000000000),
 kind text NOT NULL CHECK(kind IN ('purchase','ownership','coverage')),
 entity text NOT NULL, wallet text NOT NULL, deployment text NOT NULL,
 payload jsonb NOT NULL CHECK(octet_length(payload::text)<=32768),
 sha256 text NOT NULL
);
CREATE INDEX purchase_versions_cutoff ON purchase_versions(wallet,deployment,kind,entity,revision DESC);
CREATE TABLE purchase_observation_keys (
 wallet text NOT NULL, deployment text NOT NULL, kind text NOT NULL,
 observation_key text NOT NULL CHECK(length(observation_key) BETWEEN 1 AND 191),
 entity text NOT NULL, payload_sha256 text NOT NULL, revision bigint NOT NULL REFERENCES purchase_versions(revision),
 PRIMARY KEY(wallet,deployment,kind,observation_key)
);
CREATE TABLE purchase_rate (
 wallet text NOT NULL, deployment text NOT NULL, operation text NOT NULL,
 minute bigint NOT NULL, used integer NOT NULL,
 PRIMARY KEY(wallet,deployment,operation)
);
-- Immutable context, request aliases and every read-model version remain reconstructible.
DO $$ DECLARE tab text; BEGIN
 FOREACH tab IN ARRAY ARRAY['purchase_records','purchase_requests','purchase_signatures','purchase_attempt_links','purchase_versions','purchase_observation_keys'] LOOP
  EXECUTE format('CREATE TRIGGER purchase_immutable BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation()',tab);
 END LOOP;
END $$;
