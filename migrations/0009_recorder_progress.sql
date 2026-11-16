CREATE TABLE recorder_progress_samples (
    sample_id bigserial PRIMARY KEY,
    run_id text NOT NULL REFERENCES recorder_runs(run_id),
    epoch bigint NOT NULL,
    capture_cursor bigint NOT NULL,
    normalization_cursor bigint NOT NULL,
    recorded_ns numeric(20,0) NOT NULL
);
CREATE INDEX recorder_progress_run ON recorder_progress_samples(run_id,sample_id);
CREATE TRIGGER immutable_recorder_progress BEFORE UPDATE OR DELETE ON recorder_progress_samples FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
