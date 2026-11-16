/** Backend internal durable helper; never an HTTP admission or submission interface. */
import type {SigningWorkRef} from './devnet-signing-work-v1';
export interface DevnetSignatureReport {
 format:'setl8-devnet-signature-report-v1';reference:SigningWorkRef;
 signature_base58:string;packet_hex:string;
}
/** Fixed backend argv ['dev3000','record-publication'], strict JSON <=8192 bytes.
 * Validates exact existing prepared reference/message + configured evaluator Ed25519
 * signature + single-signature legacy original packet. Persists original bytes before
 * any future broadcaster sees them. Does not sign, broadcast, admit input or establish
 * finality. Late original reports remain evidence; expiry never authorizes replacements.
 * Automatic pipeline uses the same internal helper; no human shell step is required.
 */
