# Bounded pre-purchase read request

The exact ordered request templates are in the generated recipe. It contains public data only and has no RPC executor. SHA-256 `5faf7bec2d2ec05de2033f971d5aa9e3558c24356b28b8ec14563d31d706c16f`. Generate it from the repository root with `python3 tools/devnet_purchase_read_recipe.py`.

| Phase | Fixed requests |
| --- | --- |
| Deployment and counter | Each provider gets one `getGenesisHash` and one finalized `getMultipleAccounts` for the exact owner wallet profile. |
| Dependencies | Each provider gets one finalized `getMultipleAccounts` for the 20 exact role addresses, including the SDK-derived trading and vault trader-state PDAs for the matched counter. The same batch covers program images, purchase accounts, Rent, BTC market and Clock. |
| Original blockhash and height | Solana gets one `getLatestBlockhash` at confirmed commitment. OnFinality gets one `isBlockhashValid` for that exact hash and the same minimum context. Both providers get one confirmed `getBlockHeight`. |
| Exact message fee and Rent | Both providers get one `getFeeForMessage` for the same SDK-compiled unsigned tier-0 legacy message. Both get finalized Rent quotes for 207 and 115 bytes. Quote 56 bytes on both only if the paired wallet profile was absent. |

Use the exact two URLs in the recipe. Run at most nine calls per operator and 18 total, or eight per operator and 16 total with an existing profile. The window is 60 seconds from the first dispatch, at most five seconds per request, with one request in flight and at least one second between starts globally. Apply the listed per-slot response caps. Use one attempt per slot. On any denial, timeout, truncation, malformed or erroneous RPC response, failed validation or disagreement, preserve completed evidence and stop. Never switch providers, redirect, retry or extend the window. Record HTTP status, Retry-After if present, exact request/response bytes and hashes, context slots and decision timestamps. A later window needs its own approval. There is no simulation, wallet signature, submission, funding, recording or run write in this recipe.

Require matching genesis, provider account owners, executable flags, data, lamports and presence, and coherent minimum context slots. Authenticate both program images with the sealed adapter and run the SDK `read_configuration` on the retained BTC, config and ruleset bytes from both operators. Require matching configuration hashes, active reviewed rules, the intended tier and evaluator, and the expected token and SOL balances, then derive the counter and candidate PDA from the matched owner profile. Both expected new PDAs must be vacant. Require both quotes to corroborate the original blockhash, exact unsigned message fee and Rent formula, and reject debit, fee or rent outside the approved limits. Read-only evidence expires with the earliest applicable blockhash, quote or 60-second deadline. A quote produced here does not waive any frontend pre-wallet or post-wallet revalidation or any later owner signature. Do not retain a stale unsigned quote for later signing.

## Scope that requires separate approval

Authorize one read-only window for wallet `J95j3drvYgYNrT3cocwSoR8hWd5zsaqVr12eW7UxL7zC` and tier 0, with the exact recipe, methods, provider caps and expiry above. Prior funding, historical reads and browser activation do not grant this window. Start only once the signer owner confirms readiness of the static bootstrap and custody inputs. The run-specific signer observation plan can then bind the current counter-derived account without making an old quote usable again.

The public approval key still needed is the human approver's Ed25519 verification key as 64 lowercase hex characters. The signer owner separately supplies the approved custody config digest and final transport seal. If the user also authorizes a purchase, the distinct scope is one fresh tier-0 account, proposed maximum 30,120,000 atoms of mint `2kBKxj3TYz2UbQfVcJ5xBbWscC5hrALq7MLzJi3c1fTx`, and proposed fee plus Rent ceiling of 10,000,000 lamports. The authorization needs its own reference and expiry. The owner reviews the fresh exact purchase message in their wallet. Later verifier acquisition, evaluator grants, publication and extension/run provisioning each require their separately reviewed approval. None is inferred here.

## Installed verifier binding

The external driver now requires both `verifier_config_file_sha256` and `verifier_config_sha256` in the immutable plan. The owner-installed raw file was tested read-only through the exact resealed driver and matched both pins:

| Binding | SHA-256 |
| --- | --- |
| Installed raw config | `b4e4f0a97bd20b82b9791f93503a97dc367bf4ed68090f050b64c7ef91f6c2d7` |
| Normalized verifier identity | `55a77e94cf1219544b12a70c588aa4d847421e146fe59058496d2163f3841030` |
| External driver seal | `191b0c87583ca3b83e71f80c1a9e1fcbf33a7dbbd53d110cd18792677126779d` |

The new fixture carries both verifier pins. Its exact artifact SHA-256 is `c4261c9e6e66b0474976aac5bc0a6ba6e0c2fb589fc47948147854f35ad8bd3f`. The earlier fixture and normalization-only seal are retained as historical evidence. The gateway executable and serving recipe were left in place.
