-- Candidate-only schema. NEVER included in the ordinary migration set.
CREATE TABLE preparation_jobs (
 id text PRIMARY KEY CHECK(id ~ '^[0-9a-f]{64}$'),
 wallet text NOT NULL CHECK(wallet ~ '^[0-9a-f]{64}$'),
 operation text NOT NULL CHECK(operation IN ('context','quote','attempt')),
 request_id text NOT NULL CHECK(request_id ~ '^[0-9a-f]{64}$'),
 request_sha256 text NOT NULL,
 request jsonb NOT NULL CHECK(octet_length(request::text)<=4096),
 parent_id text,
 created_ns numeric NOT NULL, deadline_ns numeric NOT NULL CHECK(deadline_ns>created_ns),
 UNIQUE(wallet,operation,request_id)
);
CREATE INDEX preparation_jobs_owner ON preparation_jobs(wallet,id);
CREATE TABLE preparation_results (
 job_id text PRIMARY KEY REFERENCES preparation_jobs(id),
 wallet text NOT NULL,
 kind text NOT NULL CHECK(kind IN ('context','quote','attempt','failure')),
 payload jsonb NOT NULL CHECK(octet_length(payload::text)<=196608),
 sha256 text NOT NULL,
 committed_ns numeric NOT NULL
);
CREATE INDEX preparation_results_owner ON preparation_results(wallet,kind,job_id);
CREATE TABLE preparation_owner_clock(wallet text PRIMARY KEY,last_ns numeric NOT NULL);
CREATE TABLE preparation_pending_attempts (
 wallet text PRIMARY KEY, job_id text UNIQUE NOT NULL REFERENCES preparation_jobs(id)
);
-- Claim is permanent once a worker could prepare an attempt. Only a future reviewed independent
-- reconciliation mechanism may release it. No expiry/absence-of-signature unlock exists.
DO $$ DECLARE tab text; BEGIN
 FOREACH tab IN ARRAY ARRAY['preparation_jobs','preparation_results','preparation_pending_attempts'] LOOP
  EXECUTE format('CREATE TRIGGER preparation_immutable BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation()',tab);
 END LOOP;
END $$;
