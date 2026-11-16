-- Dedicated purchase observer evidence. No account registration or evaluator input.
CREATE TABLE purchase_evidence_blobs (
 sha256 text PRIMARY KEY CHECK(sha256 ~ '^[0-9a-f]{64}$'),
 raw bytea NOT NULL CHECK(octet_length(raw)<=4194305),
 CHECK(encode(sha256(raw),'hex')=sha256)
);
CREATE TABLE purchase_chain_imports (
 observation_key text PRIMARY KEY CHECK(length(observation_key) BETWEEN 1 AND 191),
 bundle_sha256 text NOT NULL CHECK(bundle_sha256 ~ '^[0-9a-f]{64}$'),
 wallet text NOT NULL CHECK(wallet ~ '^[0-9a-f]{64}$'),
 account text NOT NULL CHECK(account ~ '^[0-9a-f]{64}$'),
 provenance jsonb NOT NULL CHECK(octet_length(provenance::text)<=65536),
 payload_sha256 text NOT NULL,
 revision bigint NOT NULL REFERENCES purchase_versions(revision)
);
CREATE INDEX purchase_chain_imports_owner ON purchase_chain_imports(wallet,account,revision);
CREATE TRIGGER purchase_blob_immutable BEFORE UPDATE OR DELETE ON purchase_evidence_blobs FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TRIGGER purchase_import_immutable BEFORE UPDATE OR DELETE ON purchase_chain_imports FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();

-- Compact ordered JSON for the same integer/string DTOs hashed by serde_json/Python.
-- Used only for bounded purchase status records, never provider floating-point display data.
CREATE FUNCTION purchase_json_canonical(v jsonb) RETURNS text LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE result text;
BEGIN
 CASE jsonb_typeof(v)
 WHEN 'object' THEN
  SELECT '{'||COALESCE(string_agg(to_jsonb(key)::text||':'||purchase_json_canonical(value),',' ORDER BY key COLLATE "C"),'')||'}' INTO result FROM jsonb_each(v);
 WHEN 'array' THEN
  SELECT '['||COALESCE(string_agg(purchase_json_canonical(value),',' ORDER BY ord),'')||']' INTO result FROM jsonb_array_elements(v) WITH ORDINALITY AS a(value,ord);
 ELSE result:=v::text;
 END CASE;
 RETURN result;
END $$;
