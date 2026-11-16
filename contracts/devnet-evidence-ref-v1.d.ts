/** Fixed-local original byte resolver. No paths, URLs, SQL, acquisition or authority. */
import type {Hex32} from './frontend-v1';
export interface DevnetEvidenceRef {
 format:'setl8-devnet-chain-evidence-ref-v1';
 kind:'origin'|'params'|'response'|'capture_record';
 sha256:Hex32;
}
/** Fixed reviewed gateway executable, argv ['dev3000','resolve-chain-evidence'].
 * Strict JSON stdin <=1024 bytes, unknown keys rejected. Success stdout is original
 * verbatim UTF8 bytes (no JSON wrapper, no added newline), SHA256 exactly sha256.
 * Maximum stdout: origin65536; params8192; response6291456; capture_record65536 bytes.
 * Hash original bytes BEFORE JSON parsing; never decode/re-encode or truncate them.
 * Nonzero exit, missing object, hash mismatch, oversize or invalid ref => unavailable.
 * Fixed marked local DEV3000 DB55456 and current reviewed extension only. Immutable,
 * kind-scoped existing records only, no writes/provider calls or caller-selected store.
 */
