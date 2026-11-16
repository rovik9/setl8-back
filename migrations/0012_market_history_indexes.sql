-- Read acceleration only; existing immutable evidence is not rewritten.
CREATE INDEX market_samples_chart_history ON market_samples
(stream,market,((normalized->>'source_ns')::numeric),capture_seq,semantic_key COLLATE "C");
CREATE INDEX raw_observations_receive_history ON raw_observations
(stream,((envelope->>'received_ns')::numeric),capture_seq);
