-- Separate actual-devnet metadata in marked DEV3000 store; no synthetic account data.
CREATE TABLE devnet_rehearsal_schema(version integer PRIMARY KEY CHECK(version=1),sha256 text NOT NULL);
-- One operator-reviewed run is armed before wallet flow; no browser/local startup constructor.
CREATE TABLE devnet_rehearsal_runs (
 run_id text PRIMARY KEY CHECK(run_id ~ '^[0-9a-f]{64}$'),
 singleton boolean UNIQUE NOT NULL DEFAULT true CHECK(singleton),
 wallet text NOT NULL CHECK(wallet ~ '^[0-9a-f]{64}$'),
 expected_account text NOT NULL CHECK(expected_account ~ '^[0-9a-f]{64}$'),
 expected_account_address text NOT NULL,challenge_id numeric NOT NULL,tier_index integer NOT NULL,
 size_micro numeric NOT NULL,created_ns numeric NOT NULL,expires_ns numeric NOT NULL,
 backend_instance text NOT NULL,plan_bytes bytea NOT NULL,plan_sha256 text NOT NULL,
 CHECK(expires_ns>created_ns AND octet_length(plan_bytes)<=65536),
 CHECK(encode(sha256(plan_bytes),'hex')=plan_sha256)
);
CREATE TABLE devnet_rehearsal_jobs (
 job_id text PRIMARY KEY CHECK(job_id ~ '^[0-9a-f]{64}$'),
 run_id text NOT NULL REFERENCES devnet_rehearsal_runs(run_id),
 wallet text NOT NULL,kind text NOT NULL CHECK(kind IN ('purchase_origin','market_source','whole_close_source','post_journal')),
 hint jsonb NOT NULL,hint_sha256 text NOT NULL,request_id text NOT NULL,
 state text NOT NULL CHECK(state IN ('queued','observing','waiting_for_finality','waiting_for_finalized_clock','genesis_registered','source_ready','prepared_unsigned','blocked','unknown')),
 blocked_reason text,evidence_ids jsonb NOT NULL DEFAULT '[]',created_ns numeric NOT NULL,
 UNIQUE(wallet,request_id)
);
CREATE UNIQUE INDEX devnet_one_job_operation ON devnet_rehearsal_jobs(run_id,kind,(CASE WHEN kind='post_journal' THEN hint->>'stage' ELSE '' END));
CREATE FUNCTION devnet_protect_job_identity() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
 IF (NEW.job_id,NEW.run_id,NEW.wallet,NEW.kind,NEW.hint,NEW.hint_sha256,NEW.request_id,NEW.created_ns)
 IS DISTINCT FROM (OLD.job_id,OLD.run_id,OLD.wallet,OLD.kind,OLD.hint,OLD.hint_sha256,OLD.request_id,OLD.created_ns)
 THEN RAISE EXCEPTION 'immutable devnet job identity'; END IF; RETURN NEW; END $$;
CREATE TRIGGER devnet_job_identity BEFORE UPDATE ON devnet_rehearsal_jobs FOR EACH ROW EXECUTE FUNCTION devnet_protect_job_identity();
CREATE TRIGGER devnet_job_no_delete BEFORE DELETE ON devnet_rehearsal_jobs FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
-- One-use read slots are provisioned only with the reviewed operator run plan.
-- No HTTP or startup code arms them. Claimed slots cannot retry a lost response.
CREATE TABLE devnet_rehearsal_rpc_bindings (
 job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),name text NOT NULL CHECK(name IN ('chosen_blockhash','compiled_message_base64','publication_signature')),
 value_bytes bytea NOT NULL,value_sha256 text NOT NULL,source_ref text NOT NULL,
 PRIMARY KEY(job_id,name),CHECK(octet_length(value_bytes)<=4096 AND encode(sha256(value_bytes),'hex')=value_sha256)
);
CREATE TABLE devnet_rehearsal_rpc_slots (
 slot_id text PRIMARY KEY,run_id text NOT NULL REFERENCES devnet_rehearsal_runs(run_id),
 job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),
 operator text NOT NULL CHECK(operator IN ('solana_public_devnet','onfinality_public_devnet')),
 method text NOT NULL CHECK(method IN ('getGenesisHash','getMultipleAccounts','getSignatureStatuses','getTransaction','getLatestBlockhash','isBlockhashValid','getFeeForMessage','getBlockHeight')),
 params jsonb NOT NULL,params_sha256 text NOT NULL,max_bytes integer NOT NULL CHECK(max_bytes BETWEEN 1 AND 6291456),
 expires_ns numeric NOT NULL,claimed_ns numeric
);
CREATE FUNCTION devnet_protect_rpc_slot() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
 IF (NEW.slot_id,NEW.run_id,NEW.job_id,NEW.operator,NEW.method,NEW.params,NEW.params_sha256,NEW.max_bytes,NEW.expires_ns)
 IS DISTINCT FROM (OLD.slot_id,OLD.run_id,OLD.job_id,OLD.operator,OLD.method,OLD.params,OLD.params_sha256,OLD.max_bytes,OLD.expires_ns)
 OR OLD.claimed_ns IS NOT NULL OR NEW.claimed_ns IS NULL THEN RAISE EXCEPTION 'immutable devnet read slot'; END IF; RETURN NEW; END $$;
CREATE TRIGGER devnet_rpc_slot_claim BEFORE UPDATE ON devnet_rehearsal_rpc_slots FOR EACH ROW EXECUTE FUNCTION devnet_protect_rpc_slot();
CREATE TRIGGER devnet_rpc_slot_no_delete BEFORE DELETE ON devnet_rehearsal_rpc_slots FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TABLE devnet_rehearsal_rpc_captures (
 slot_id text PRIMARY KEY REFERENCES devnet_rehearsal_rpc_slots(slot_id),received_ns numeric NOT NULL,
 response bytea NOT NULL,response_sha256 text NOT NULL,http_status integer,error text,
 capture_record_bytes bytea NOT NULL,capture_id text NOT NULL UNIQUE,
 CHECK(octet_length(capture_record_bytes)<=65536 AND encode(sha256(capture_record_bytes),'hex')=capture_id),
 CHECK(octet_length(response)<=6291457 AND encode(sha256(response),'hex')=response_sha256)
);
CREATE TABLE devnet_rehearsal_evidence_blobs(sha256 text PRIMARY KEY,body bytea NOT NULL,CHECK(octet_length(body)<=6291456 AND encode(sha256(body),'hex')=sha256));
CREATE TABLE devnet_rehearsal_stage_contexts(id bigserial PRIMARY KEY,job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),received_ns numeric NOT NULL,evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,CHECK(octet_length(evidence_bytes)<=65536 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256));
CREATE TABLE devnet_rehearsal_source_attempts(job_id text PRIMARY KEY REFERENCES devnet_rehearsal_jobs(job_id),claimed_ns numeric NOT NULL,receipt_ns numeric,receipt_bytes bytea,receipt_sha256 text,error text);
CREATE FUNCTION devnet_start_source_attempt() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
 IF NEW.claimed_ns<=0 OR NEW.receipt_ns IS NOT NULL OR NEW.receipt_bytes IS NOT NULL OR NEW.receipt_sha256 IS NOT NULL OR NEW.error IS NOT NULL THEN RAISE EXCEPTION 'source attempt must begin as durable claim only'; END IF; RETURN NEW; END $$;
CREATE TRIGGER devnet_source_attempt_start BEFORE INSERT ON devnet_rehearsal_source_attempts FOR EACH ROW EXECUTE FUNCTION devnet_start_source_attempt();
CREATE FUNCTION devnet_protect_source_attempt() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
 IF (NEW.job_id,NEW.claimed_ns) IS DISTINCT FROM (OLD.job_id,OLD.claimed_ns)
 OR OLD.receipt_ns IS NOT NULL OR OLD.receipt_bytes IS NOT NULL OR OLD.receipt_sha256 IS NOT NULL OR OLD.error IS NOT NULL
 OR NOT ((NEW.error IS NOT NULL AND NEW.receipt_ns IS NULL AND NEW.receipt_bytes IS NULL AND NEW.receipt_sha256 IS NULL)
 OR (NEW.error IS NULL AND NEW.receipt_ns IS NOT NULL AND NEW.receipt_ns>=NEW.claimed_ns AND NEW.receipt_bytes IS NOT NULL
 AND octet_length(NEW.receipt_bytes)<=131072 AND encode(sha256(NEW.receipt_bytes),'hex') IS NOT DISTINCT FROM NEW.receipt_sha256))
 THEN RAISE EXCEPTION 'source attempt may complete exactly once'; END IF; RETURN NEW; END $$;
CREATE TRIGGER devnet_source_attempt_completion BEFORE UPDATE ON devnet_rehearsal_source_attempts FOR EACH ROW EXECUTE FUNCTION devnet_protect_source_attempt();
CREATE TRIGGER devnet_source_attempt_no_delete BEFORE DELETE ON devnet_rehearsal_source_attempts FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation();
CREATE TABLE devnet_rehearsal_accounts (
 singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
 account text UNIQUE NOT NULL REFERENCES accounts(account), wallet text NOT NULL,
 account_address text NOT NULL, genesis_proof_sha256 text NOT NULL,
 configuration_sha256 text NOT NULL, origin_evidence_ref text NOT NULL,
 sdk_source_sha256 text NOT NULL, descriptor_sha256 text NOT NULL,
 registered_ns numeric NOT NULL,
 CHECK(sdk_source_sha256='b95cd2ccc6351c393e98db4acd069df7df23ee027e155d85b04c5559fec4e84f'),
 CHECK(descriptor_sha256='077ff530b2e8b48e676622dd1d5b1369e9c99d5c3ddcd8e5e7edd315783bd6b6')
);
CREATE TABLE devnet_rehearsal_go (
 id text PRIMARY KEY, account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),
 stage text NOT NULL CHECK(stage IN ('market','whole_close')),
 source_stream text NOT NULL, source_capture_ref text NOT NULL UNIQUE,
 verifier_receive_ns numeric NOT NULL,backend_receive_ns numeric NOT NULL,
 observation jsonb NOT NULL, observation_sha256 text NOT NULL,
 chain_snapshot_ref text NOT NULL, chain_received_ns numeric NOT NULL,
 configuration_sha256 text NOT NULL, created_ns numeric NOT NULL, expires_ns numeric NOT NULL,
 source_input jsonb NOT NULL,
 CHECK(expires_ns>created_ns AND expires_ns<=created_ns+15000000000)
);
CREATE TABLE devnet_rehearsal_preflights (
 id text PRIMARY KEY,account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),nonce bigint NOT NULL,
 signed_intent_sha256 text NOT NULL,source_input jsonb NOT NULL,arrival_ns numeric NOT NULL,completed_ns numeric NOT NULL,
 validated boolean NOT NULL,evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,
 CHECK(octet_length(evidence_bytes)<=1048576 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256)
);
CREATE TABLE devnet_rehearsal_intents (
 account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),nonce bigint NOT NULL,
 kind text NOT NULL CHECK(kind IN ('market','whole_close')),
 sample_input_seq bigint NOT NULL,arrival_tick_input_seq bigint NOT NULL,input_seq bigint NOT NULL,
 admitted_ns numeric NOT NULL,arrival_second bigint NOT NULL,go_id text NOT NULL REFERENCES devnet_rehearsal_go(id),
 signed_intent_json_sha256 text NOT NULL,preflight_id text REFERENCES devnet_rehearsal_preflights(id),commit_ns numeric,
 PRIMARY KEY(account,nonce),UNIQUE(account,kind),
 CHECK(arrival_second>=0 AND floor(admitted_ns/1000000000)=arrival_second)
);
CREATE TABLE devnet_rehearsal_barriers (
 id bigserial PRIMARY KEY,account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),
 reason text NOT NULL,evidence jsonb NOT NULL,created_ns numeric NOT NULL
);
CREATE TABLE devnet_rehearsal_finalized_heads (
 account text NOT NULL REFERENCES devnet_rehearsal_accounts(account), seq numeric NOT NULL,
 journal_hash text NOT NULL,slot numeric NOT NULL,evidence_ref text NOT NULL,
 PRIMARY KEY(account,seq)
);
CREATE TABLE devnet_rehearsal_drains (
 account text NOT NULL,nonce bigint NOT NULL,tick_input_seq bigint NOT NULL,drain_input_seq bigint NOT NULL,
 PRIMARY KEY(account,nonce),FOREIGN KEY(account,nonce) REFERENCES devnet_rehearsal_intents(account,nonce)
);
CREATE TABLE devnet_rehearsal_worker_state (
 account text PRIMARY KEY REFERENCES devnet_rehearsal_accounts(account),
 state text NOT NULL,last_error text,retry_after_ns numeric NOT NULL DEFAULT 0
);
CREATE TABLE devnet_rehearsal_publication_attempts (
 id text PRIMARY KEY,account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),
 work_id bigint NOT NULL REFERENCES journal_work(work_id),
 state text NOT NULL CHECK(state IN ('prepared','reported','unknown','finalized','blocked')),
 message_sha256 text NOT NULL,signature text,recorded_ns numeric NOT NULL,evidence jsonb NOT NULL
);
-- Produced only by reviewed publisher; absent row keeps local signing resolver unavailable.
CREATE TABLE devnet_rehearsal_signer_calls(job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),command text NOT NULL CHECK(command IN ('prepare','release','recover-signature','reconcile','reconcile-recover')),request_bytes bytea NOT NULL,request_sha256 text NOT NULL,claimed_ns numeric NOT NULL,PRIMARY KEY(job_id,command),CHECK(octet_length(request_bytes)<=65536 AND encode(sha256(request_bytes),'hex')=request_sha256));
CREATE TABLE devnet_rehearsal_signer_results(job_id text NOT NULL,command text NOT NULL,stdout bytea NOT NULL,stderr bytea NOT NULL,exit_code integer,error text,received_ns numeric NOT NULL,PRIMARY KEY(job_id,command),FOREIGN KEY(job_id,command) REFERENCES devnet_rehearsal_signer_calls(job_id,command),CHECK(octet_length(stdout)+octet_length(stderr)<=65536));
CREATE TABLE devnet_rehearsal_send_attempts(work_id bigint PRIMARY KEY REFERENCES journal_work(work_id),signature text NOT NULL,packet_sha256 text NOT NULL,request_bytes bytea NOT NULL,request_sha256 text NOT NULL,claimed_ns numeric NOT NULL,CHECK(octet_length(request_bytes)<=8192 AND encode(sha256(request_bytes),'hex')=request_sha256));
CREATE TABLE devnet_rehearsal_send_results(work_id bigint PRIMARY KEY REFERENCES devnet_rehearsal_send_attempts(work_id),http_status integer,response bytea NOT NULL,response_sha256 text NOT NULL,error text,received_ns numeric NOT NULL,CHECK(octet_length(response)<=65536 AND encode(sha256(response),'hex')=response_sha256));
CREATE TABLE devnet_rehearsal_no_send(work_id bigint PRIMARY KEY REFERENCES journal_work(work_id),reason text NOT NULL,recorded_ns numeric NOT NULL);
CREATE TABLE devnet_rehearsal_signer_finality_acks(work_id bigint PRIMARY KEY REFERENCES journal_work(work_id),job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),identity text NOT NULL,evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,CHECK(octet_length(evidence_bytes)<=65536 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256));
CREATE TABLE devnet_rehearsal_signature_reports(work_id bigint PRIMARY KEY REFERENCES journal_work(work_id),work_evidence_id text NOT NULL UNIQUE,signature text NOT NULL UNIQUE,packet bytea NOT NULL,report_bytes bytea NOT NULL,report_sha256 text NOT NULL,reported_ns numeric NOT NULL,CHECK(octet_length(packet)<=1232 AND octet_length(report_bytes)<=8192 AND encode(sha256(report_bytes),'hex')=report_sha256));
CREATE TABLE devnet_rehearsal_origin_waits(job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),round integer NOT NULL CHECK(round BETWEEN 0 AND 2),evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,received_ns numeric NOT NULL,PRIMARY KEY(job_id,round),CHECK(octet_length(evidence_bytes)<=65536 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256));
CREATE TABLE devnet_rehearsal_finality_rounds(job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),round integer NOT NULL CHECK(round BETWEEN 0 AND 2),evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,received_ns numeric NOT NULL,PRIMARY KEY(job_id,round),CHECK(octet_length(evidence_bytes)<=65536 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256));
CREATE TABLE devnet_rehearsal_publication_rounds(job_id text NOT NULL REFERENCES devnet_rehearsal_jobs(job_id),round integer NOT NULL CHECK(round BETWEEN 0 AND 2),evidence_bytes bytea NOT NULL,evidence_sha256 text NOT NULL,received_ns numeric NOT NULL,PRIMARY KEY(job_id,round),CHECK(octet_length(evidence_bytes)<=65536 AND encode(sha256(evidence_bytes),'hex')=evidence_sha256));
CREATE TABLE devnet_rehearsal_work_contexts (
 work_evidence_id text PRIMARY KEY,work_evidence_sha256 text NOT NULL,
 account text NOT NULL REFERENCES devnet_rehearsal_accounts(account),
 work_id bigint NOT NULL REFERENCES journal_work(work_id),
 attempt_id bigint UNIQUE NOT NULL REFERENCES publication_attempts(attempt_id),
 reference jsonb NOT NULL,trusted_work_bytes bytea NOT NULL,
 work_evidence_bytes bytea NOT NULL,work_payload_bytes bytea NOT NULL,
 stage_grant jsonb,
 CHECK(octet_length(trusted_work_bytes)<=65536),
 CHECK(octet_length(work_evidence_bytes)<=65536),
 CHECK(octet_length(work_payload_bytes)<=65536)
);
DO $$ DECLARE tab text; BEGIN
 FOREACH tab IN ARRAY ARRAY['devnet_rehearsal_signer_calls','devnet_rehearsal_signer_results','devnet_rehearsal_send_attempts','devnet_rehearsal_send_results','devnet_rehearsal_no_send','devnet_rehearsal_signer_finality_acks','devnet_rehearsal_origin_waits','devnet_rehearsal_signature_reports','devnet_rehearsal_finality_rounds','devnet_rehearsal_publication_rounds','devnet_rehearsal_rpc_bindings','devnet_rehearsal_stage_contexts','devnet_rehearsal_evidence_blobs','devnet_rehearsal_preflights','devnet_rehearsal_rpc_captures','devnet_rehearsal_runs','devnet_rehearsal_schema','devnet_rehearsal_accounts','devnet_rehearsal_go','devnet_rehearsal_intents','devnet_rehearsal_barriers','devnet_rehearsal_finalized_heads','devnet_rehearsal_drains','devnet_rehearsal_publication_attempts','devnet_rehearsal_work_contexts'] LOOP
  EXECUTE format('CREATE TRIGGER devnet_rehearsal_immutable BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_history_mutation()',tab);
 END LOOP;
END $$;
