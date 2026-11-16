-- Lifecycle observations already live durably in immutable chain_events and
-- chain_blocks. Expose the finalized subset for review without copying history
-- or turning finality into evaluator application authority. Earlier deliveries
-- remain visible as already_delivered; never erase or re-enqueue them.
CREATE VIEW chain_lifecycle_review AS
SELECT e.network, e.slot, e.blockhash, e.event_index,
       e.event->>'account' AS account,
       e.event->'input'->>'type' AS lifecycle_type,
       'chain:' || e.network || ':' || e.slot::text || ':' || e.event_index::text AS observation_ref,
       e.event AS decoded_effect,
       b.payload_sha256 AS block_payload_sha256,
       b.evidence AS block_evidence,
       CASE WHEN d.input_seq IS NULL THEN 'parked_operator_review'
            ELSE 'already_delivered' END AS review_state,
       d.input_seq AS prior_input_seq,
       i.input AS prior_input,
       i.input_sha256 AS prior_input_sha256
FROM chain_events e
JOIN chain_block_status s USING(network,slot,blockhash)
JOIN chain_blocks b USING(network,slot,blockhash)
LEFT JOIN chain_deliveries d
       ON d.network=e.network AND d.slot=e.slot AND d.event_index=e.event_index
          AND d.account=e.event->>'account'
LEFT JOIN ordered_inputs i ON i.account=d.account AND i.input_seq=d.input_seq
WHERE s.state='finalized' AND e.event->>'kind'='account_input';

COMMENT ON VIEW chain_lifecycle_review IS
'Read-only finalized lifecycle evidence. Application is operator-only pending the reviewed runtime lifecycle contract. A future application must retain provenance, reuse observation_ref as the idempotency key, check prior delivery and atomically record its chain_deliveries receipt; finality alone never authorizes application.';
