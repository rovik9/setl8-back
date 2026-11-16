# Fresh preparation candidate design — separate and inactive

The accepted running read/auth service9e30e9 and its55452 store remain unchanged. This slice builds separately under `.local/p30-preparation/target`; its candidate schema is applied only to disposable validation stores. No listener, quote admission or wallet action is activated. No real signing or broadcast method exists. Frozen e2a5 purchase HTTP declaration remains unchanged.

The separately versioned interface is [purchase-preparation-v2.d.ts](../contracts/purchase-preparation-v2.d.ts). Wallet identity comes only from the existing authenticated session. No request accepts a wallet override, RPC URL/history scope, expected account, token amount or trusted blockhash/height. All responses keep `wallet_action_authorized:false`; durable acknowledgment is not permission to prompt/sign/send.

1. An owner-bound context job acquires exact approved finalized program/config/USDC/wallet/token dependencies, preserving request/response bytes and source/receive context. It returns at most ten decoded USDC offers (hard bound20), with explicit missing-ATA/insufficient-funds/config/counter/unavailable state. It does not manufacture accounts or use USDT as fallback.
2. An owner-bound quote job chooses one tier/optional exact-u64 priority price from that context. Solana public devnet supplies one selected latest blockhash/last-valid height; OnFinality corroborates that exact hash's validity. Their latest blocks/heights need not be equal. Context floors never imply an exact bank. Exact SDK/Rust message fee and size-specific rent evidence are retained; unsigned simulation preserves this selected hash (`sigVerify:false`, `replaceRecentBlockhash:false`) and is never execution/payment evidence.
3. Before a durable attempt acknowledgment, the exact browser-generated legacy MESSAGE is officially parsed/sanitized and checked against the bound quote's SDK instruction semantics, payer, addresses, privilege union, compute budget/priority and selected blockhash. Rust/TS key ordering can differ; hashes are not substituted. The actual browser bytes are repriced/resimulated with fresh owner state. Changed values/config/counter requires explicit re-review. A changed/expired blockhash requires a new reviewed context; it is not silently replaced.
4. The exact wallet/deployment/request/quote/account/message/blockhash/height is committed atomically before acknowledgment, with a V1 tracking ID for the unchanged signature-report/uncertain APIs. Exact retries recover the original acknowledgment. A prepared/unknown outcome blocks a new attempt until independently reconciled; time, a missing signature or simulation does not unlock repayment.

Shared policy remains one in-flight/at most one request per second per approved operator, bounded bytes/accounts/time and persisted cooldown/denial state. Each service acquisition job is owner-bound, durable/idempotent and bounded; expired interrupted work stays unavailable/unknown rather than automatically retrying providers. No per-browser uncontrolled fanout. Evidence max age60s; quote lifetime30s capped by oldest evidence expiry, no clock rollback/future/missing evidence. All price/fee/rent/height/time arithmetic uses exact integers/decimal strings.

The staged quote has no on-chain debit cap or expiry guard. Canonical open_account reads tier price/fee at execution. User-clicked wallet action/send requires a later concrete authorization after code and flow review; this work implements no workaround or authorization shortcut.

## Actual validation budget, decided before capture

At most24 new read-only provider calls across one fixed funded public A1 candidate and one public disposable unfunded identity, without HTTP impersonation or private-key access. No polling/retry/history/airdrop/mint/transfer/ATA creation/send method is allowed.

- Funded context: two genesis + two wallet-profile pre-reads + two full finalized batches (program images, exact USDC/config/token dependencies, payer and expected next vault record):6 calls.
- Selected hash/height: one primary `getLatestBlockhash`, one secondary `isBlockhashValid`, two `getBlockHeight`:4 calls. No equality requirement between independently advancing providers.
- Exact fee: two `getFeeForMessage`:2 calls. Fee totals include configured priority; do not double-count it.
- Required new-account rent for the funded existing-profile A1: two sizes at both sources:4 calls. Rent method supplies no context slot; retain that limitation.
- Optional exact unsigned simulation at both sources:2 calls.
- Unfunded context: at most6 calls; explicit missing profile/ATA/funds stops before cost/simulation calls.

That is18+6=24 maximum, fewer on any unavailability/denial. New-profile rent paths and browser-message revalidation are additionally exercised offline using deterministic disposable fixtures. The actual job remains unadmitted candidate evidence and cannot write the running store or activate the service.

Primary RPC documentation consulted: [getLatestBlockhash](https://solana.com/docs/rpc/http/getlatestblockhash), [isBlockhashValid](https://solana.com/docs/rpc/http/isblockhashvalid), [getBlockHeight](https://solana.com/docs/rpc/http/getblockheight), [getFeeForMessage](https://solana.com/docs/rpc/http/getfeeformessage), [getMinimumBalanceForRentExemption](https://solana.com/docs/rpc/http/getminimumbalanceforrentexemption), [simulateTransaction](https://solana.com/docs/rpc/http/simulatetransaction). These specify the method/context/result semantics; they do not attest public operator capacity, continued availability or a fixed bank.
