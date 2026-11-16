# Controlled local validation handoff

The reviewed source built offline with Rust 1.94.0 for arm64 macOS. The build used its own Cargo target and a read-only, content-addressed executable. The executable SHA-256 is `39b1d2b5dd368e992df5c5a38da6509ee0db6992d4ae9810a571ec2ada8fd860`. The recipe SHA-256 is `a3545f16e27b76701ee12fe1028d70d49560225e629ecfb1947103de21a06370`. The recipe records 126 compiled inputs, the 14 ordinary migrations, the development extension hashes and the exact toolchain. [Build recipe](../.local/devnet-controlled-build-20261104/build-recipe.json) · [Build log](../.local/devnet-controlled-build-20261104/build.log)

Run the build from the repository root to preserve the compile-time path used by the marked profile guard.

```sh
cd /Users/rovik/Documents/setl8-back
CARGO_TARGET_DIR="$PWD/.local/devnet-controlled-build-20261104/target" \
  cargo build --locked --offline -p setl8-gateway
```

The build rechecked the source handoff manifest, root runtime and SDK pins and the independently provisioned dev.6 SDK. The active frontend, gateway and PostgreSQL listeners stayed on ports 3000, 8792 and 55456 with PIDs 83817, 53119 and 53107.

## Disposable auth and read validation

From the backend root, with port 55460 free, use `python3 tools/run_devnet_candidate_tests.py`. This is the existing test harness for the reviewed source. It creates its own marked fixture database, starts an ephemeral HTTP listener inside the Rust test and performs real HTTP requests with the ordinary router's exact Host and Origin. It signs the login challenge with a disposable wallet and checks authenticated historical read bytes, authentication, origin and request limits. It uses the packaged historical A1 example. Existing database history is outside this fixture. The harness stops its own PostgreSQL on exit. The saved exact-source campaign passed six checks. [Disposable proof](../.local/devnet-validation/20261104T051328Z/commands.log)

The sealed executable has no alternate DEV3000 listener or database selection. `dev3000 serve` requires numeric loopback port 8792, the specific database at 55456, its profile marker and the exact PostgreSQL data directory. Ordinary `serve` requires the fixed 8788 audience. The disposable harness exercises auth and reads without the production entry point and does not provide a second frontend browser workspace. Its proof cannot substitute for browser checks on a future owner-activated build.

## Owner-scoped replacement and rollback

The existing launcher checks ownership, listener PID and process identity before stop, and refuses rebuild or adoption of active or borrowed resources. The supported launcher lifecycle is the recorded owner stopping its own DEV3000 profile, building with the launcher, and starting with the same owner. It can stop that owner's PostgreSQL as part of this sequence. This requires its own approved maintenance window. Other profiles and frontend 3000 are outside that lifecycle.

There is no supported launcher command to adopt this isolated executable in the active profile, replace only the gateway while retaining PostgreSQL, or switch back to a supplied prior recipe. A gateway-only procedure requires owner review before any manual state update. Retain the old content-addressed executable and the original profile and build records, verify process identity and unchanged ordinary migration hashes, and keep the candidate extension absent for an initial auth/read-only replacement. Under a separately reviewed launcher procedure, rollback means returning to the retained executable and record for the same marked store. The existing launcher freshness check must remain in effect. No replacement or rollback was executed in this handoff.

## Staged-grant candidate and gateway-only switch

The preceding sections record the earlier build and the launcher capability at that checkpoint. The staged-grant build supersedes it for current-source validation. The prior isolated executable and recipe remain archived. The new offline build reused the isolated Cargo target and wrote a separate read-only executable and recipe.

| Artifact | SHA-256 |
| --- | --- |
| Staged gateway executable | `003baddd6ebd9ebf789594cb637950e38a954efb7ae8b0ef0ced451339a00296` |
| Staged build recipe | `6eb9404797cadb87cbff3302f557d9e151ad617fb857376697097ed4cbe3b997` |
| Staged signer public-code transport inventory | `971fc963e711a72711097bc79fe3b30e7cd9fab435d60db10ee461f235ae9738` |

For a separately authorized local read-only maintenance window, the recorded gateway owner can run these commands from the backend root. The replacement keeps the numeric bind at `127.0.0.1:8792`, the HTTP audience at `http://localhost:8792` and the frontend origin at `http://localhost:3000`.

```sh
cd /Users/rovik/Documents/setl8-back
python3 tools/dev3000_gateway_switch.py activate \
  --owner frontend-ab63d8fd-a692-4f45-b009-0f91cd82263c \
  --recipe .local/devnet-staged-build-20261104/build-recipe.json \
  --recipe-sha256 6eb9404797cadb87cbff3302f557d9e151ad617fb857376697097ed4cbe3b997
```

```sh
cd /Users/rovik/Documents/setl8-back
python3 tools/dev3000_gateway_switch.py rollback \
  --owner frontend-ab63d8fd-a692-4f45-b009-0f91cd82263c
```

Activation requires the original running owned gateway, verified current source and pins, all 14 ordinary migrations and an absent devnet extension. It retains the exact prior gateway recipe and the marked PostgreSQL process and lineage before stopping the gateway. It validates readiness for the same origin after startup. Rollback uses the retained prior artifact and refuses database or ownership drift. Neither command runs a migration. Nine launcher and switch tests passed with mocked process control. Neither command was invoked on a running service. The six disposable HTTP checks above are from the prior sealed build. A browser check after an authorized switch remains outstanding.

Read-only snapshots of the four existing stores matched the prior evidence for ordered inputs, processing results, raw observations, lineages and schema versions. The development extension remained absent. Existing listeners on 3000, 8788, 8790, 8791, 8792 and 55456 retained their PIDs.
