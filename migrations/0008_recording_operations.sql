-- Operational state only. Existing raw/normalization evidence and pins are unchanged.
CREATE TABLE recorder_runs (
    run_id text PRIMARY KEY CHECK(length(run_id) BETWEEN 1 AND 80),
    stream text NOT NULL REFERENCES observation_streams(stream),
    config jsonb NOT NULL,
    state text NOT NULL CHECK(state IN ('running','stopped','blocked')),
    stop_requested boolean NOT NULL DEFAULT false,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE recorder_owners (
    stream text PRIMARY KEY REFERENCES observation_streams(stream),
    run_id text NOT NULL REFERENCES recorder_runs(run_id),
    holder text NOT NULL,
    epoch bigint NOT NULL,
    lease_until timestamptz NOT NULL
);
CREATE TABLE recorder_episodes (
    stream text NOT NULL,
    epoch bigint NOT NULL,
    run_id text NOT NULL REFERENCES recorder_runs(run_id),
    holder text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    ended_at timestamptz,
    state text NOT NULL,
    PRIMARY KEY(stream,epoch)
);
CREATE TABLE recorder_events (
    event_id bigserial PRIMARY KEY,
    run_id text NOT NULL REFERENCES recorder_runs(run_id),
    epoch bigint NOT NULL,
    kind text NOT NULL,
    details jsonb NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX recorder_events_run ON recorder_events(run_id,event_id);
CREATE TRIGGER immutable_recorder_events BEFORE UPDATE OR DELETE ON recorder_events FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TABLE recorder_providers (
    run_id text NOT NULL REFERENCES recorder_runs(run_id),
    provider text NOT NULL CHECK(provider IN ('gmx_http','hl_http','hl_ws','internal')),
    epoch bigint NOT NULL,
    state text NOT NULL,
    last_capture bigint,
    last_success bigint,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,provider)
);
CREATE TABLE observation_timings (
    stream text NOT NULL,
    capture_seq bigint NOT NULL,
    stage text NOT NULL CHECK(stage IN ('raw_recorded','normalization_recorded')),
    recorded_ns numeric(20,0) NOT NULL,
    PRIMARY KEY(stream,capture_seq,stage),
    FOREIGN KEY(stream,capture_seq) REFERENCES raw_observations(stream,capture_seq)
);
CREATE FUNCTION record_observation_time() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO observation_timings(stream,capture_seq,stage,recorded_ns)
    VALUES(NEW.stream,NEW.capture_seq,TG_ARGV[0],trunc(extract(epoch FROM clock_timestamp())*1000000000));
    RETURN NEW;
END $$;
CREATE TRIGGER raw_record_time AFTER INSERT ON raw_observations FOR EACH ROW EXECUTE FUNCTION record_observation_time('raw_recorded');
CREATE TRIGGER normalization_record_time AFTER INSERT ON normalization_results FOR EACH ROW EXECUTE FUNCTION record_observation_time('normalization_recorded');
CREATE TRIGGER immutable_observation_timings BEFORE UPDATE OR DELETE ON observation_timings FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
-- No fabricated timing backfill for captures normalized before this migration.
CREATE TABLE archive_operations (
    operation_id bigserial PRIMARY KEY,
    stream text NOT NULL,
    operation text NOT NULL CHECK(operation IN ('export','verify')),
    path text NOT NULL,
    through_seq bigint,
    state text NOT NULL CHECK(state IN ('started','complete','failed')),
    manifest_sha256 text,
    error_code text,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE FUNCTION protect_recorder_config() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.run_id<>OLD.run_id OR NEW.stream<>OLD.stream OR NEW.config<>OLD.config THEN RAISE EXCEPTION 'immutable recording run configuration'; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER immutable_recorder_config BEFORE UPDATE ON recorder_runs FOR EACH ROW EXECUTE FUNCTION protect_recorder_config();
