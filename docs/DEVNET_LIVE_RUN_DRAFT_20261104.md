# First BTC devnet run review draft

This draft has no run ID, acquisition slots, authority artifacts or activation record. Proposed scope comes from the prior owner checkout review and requires fresh confirmation for this run.

| Item | Proposed limit |
| --- | --- |
| Owner wallet | `J95j3drvYgYNrT3cocwSoR8hWd5zsaqVr12eW7UxL7zC` |
| Purchase | One fresh tier 0 account of 2,500,000,000 micro-USD. Confirm actual counter and PDA first. Historical review expected counter 0 and PDA `9aLv8BzUCAjYWnAav75K9aeSHnZAKKFu26VmEVyhcYxT`. |
| Purchase mint and debit | Candidate devnet test mint `2kBKxj3TYz2UbQfVcJ5xBbWscC5hrALq7MLzJi3c1fTx`, subject to fresh SDK configuration and wallet ATA check. Maximum 30,120,000 token atoms and 10,000,000 lamports fee plus rent. |
| Orders | BTC market 0, Market nonce 1 up to 10,000 units at scale 1,000,000, min and step 200. Whole Close nonce 2, quantity zero and wire target nonce zero. |
| Evaluator | Expected public identity `9kSc8VXbUgRKwxcVaqBPnraZzE5eLT2cGP8bcqy7Kpb7`, recheck current onchain configuration. |
| Journal cost | Up to two `post_journal` packets. At most 10,000 lamports per packet and 20,000 in total. Zero priority fee and rent. Each send gets one durable claim. |
| Time | Proposed 30-minute maximum from a future approved start. Source freshness and prepared publication context each retain their existing 15-second bound. Wallet time remains within the existing five-second skew check. |
| Source | One verifier-owned GMX Open burst and one Close burst. Each uses the fixed token and ticker requests. |
| Read budget | Draft reserves 120 backend read slots within the 128-slot implementation limit. Signer budget is proposed at 72 total requests, 36 per named operator. Frontend purchase observations require their own separate budget. |

The backend slot draft allocates 14 slots for two purchase receipt rounds and the origin snapshot, 24 for pre/post source snapshots, 52 for two publication preparation rounds per stage, and 30 for two Market finality rounds and one Close finality round. The signer proposal allows six calls per operator at each prepare and release and three per operator at each finality acknowledgment, with one extra acknowledgment call per stage. Exact request parameters, response caps and elapsed-time offsets must be reviewed before allocation. Proposed receipt offsets are immediate and 15 seconds later where a second round exists. A single Close finality round should start 15 seconds after reporting its signature. Publication Clock offsets are immediate and four seconds later. Each scheduled round remains subject to expiry, and an uncertain claim spends its slot.

## Evidence sequence and review gates

1. Confirm the intended wallet and marked local profile. Confirm the candidate gateway, signer, verifier and SDK identities. Snapshot local history and lineage read-only. Review the separate read budget before any provider access.
2. Read current genesis, program images, configuration, owner balance, mint, ATA, counter and SDK-derived account. Review the exact purchase fee, rent and debit and obtain separate purchase authority. Observe the original finalized purchase and corroborate fresh account genesis.
3. Review the BTC source context and collect the single approved Open burst with pre/post chain evidence. Admit the original Market wallet signature and replay its committed prefix to obtain the canonical Market work.
4. Review the exact Market semantic work and its separate signer grant. Prepare the short-lived message under the reviewed stage mechanism. Verify the signer result, send the original packet at most once under separate submission authority, and record both backend finality and the signer's acknowledgment.
5. Use that exact finalized predecessor for the separate Close source request. Repeat the evidence and approval sequence for whole Close. Preserve both original packets, receipts and acknowledgments. Stop at any expired context, uncertain claim, configuration drift, mismatched predecessor or exhausted budget.

## Blocking contract in the sealed build

The sealed signer requires both exact journal semantic hashes and both wallet intent hashes in a single pinned grant. The Close journal cannot be known before Market finality and acknowledgment. The immutable run and one-use backend release claim also prevent treating an absent grant as a retryable release. A human approval after compilation may outlast the 15-second message context.

The staged contract under review needs a way to approve exact committed semantic work per stage, keep the bounded run immutable, and wait without consuming a release claim. The short-lived message must be compiled after the relevant grant is ready, or an explicitly reviewed unsigned-only renewal must preserve the original journal and wallet/source facts. This draft remains blocked pending that contract and its connected proof.

## Staged-grant source checkpoint

The preceding blocker records the earlier single-grant signer. The current candidate stages authority on the exact immutable committed Market job, then on the exact Close job after the original Market finality acknowledgment. An absent grant leaves the job queued with `waiting_for_stage_grant`. No publication read slot, compile context or release claim is consumed while waiting. The queued job's first evidence ID identifies the exact semantic JSON bytes by SHA-256 in `devnet_rehearsal_evidence_blobs`. An operator can inspect them using a read-only join from `devnet_rehearsal_jobs.evidence_ids->>0` to `devnet_rehearsal_evidence_blobs.sha256` and verify the hash over the stored body.

The backend binds the precompile grant digest and deadline into private prepared-work evidence. Before recording the one-use release claim it requires the same digest and deadline from the signer's postcompile readiness check, tied to the exact message hash and signer identity. The release request carries that binding. The signer verifies the detached Ed25519 approval over the domain `setl8-p30-stage-grant-approval-v1`, a NUL byte and the 32 raw SHA-256 bytes of the verbatim grant JSON. The signature artifact contains 128 lowercase hexadecimal characters followed by LF. A Close grant names the original finalized Market signer identity and its grant digest and may have a later expiry within the same immutable run deadline.

The connected offline fixture matched the backend's Market and Close semantic hashes to the sealed signer implementation, verified disposable detached approval, rejected altered bytes, expired stages and a missing predecessor, and confirmed the Close reservation waits for the modeled Market acknowledgment. The fixture imported public validator modules and used a disposable signer ledger. It made no provider calls and exercised no operational signer CLI, custody, real release or submission. Real timing across the bounded signer observations and the 15-second compile context still needs review. The public approval key and custody pins are unconfigured. This draft remains unarmed and has no live budget or authority.
