# Windows mixed-version Devnet test

The 1.0.81 Windows portable archive ships node, CLI wallet and miner binaries that
report version 1.0.71. This test pairs those exact executables with a release
build of the current checkout. It exits on the first mismatch and outputs a JSON
report only after all comparisons and clean-up succeed.

## Run offline

Use a clean checkout on Windows x64, PowerShell 7, Rust with the MSVC linker,
Python 3.11 or newer, psutil, and the locked Cargo dependencies already cached.
Stage the 1.0.81 release archive at
`target/release-1.0.81/final/out/genoryn-krypton-1.0.81-windows-x64-portable.zip`.
Place the corresponding `SHA256SUMS` and `SHA256SUMS.sig` beside it. The script
checks both signatures using the project's public key, then checks the archive
digest against both the signed manifest and a pinned value before extracting
just the three required executables. It never launches installed wallet or node
binaries.

From the repository root in a fresh shell, run one test at a time.

```powershell
$ErrorActionPreference = 'Stop'
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target/qa82/compat-build'
$env:CARGO_BUILD_JOBS = '5'
$run = New-Item -ItemType Directory -Force 'target/qa82/devnet'
cargo build --release --locked --offline -p kryptond -p krypton-wallet-cli -p krypton-miner --message-format=json-render-diagnostics | Set-Content -Encoding utf8 (Join-Path $run 'build.jsonl')
if ($LASTEXITCODE) { throw 'Candidate build failed' }
cargo build --release --locked --offline -p krypton-release
if ($LASTEXITCODE) { throw 'Verifier build failed' }
python -B -X utf8 tools/compat/devnet.py
if ($LASTEXITCODE) { throw 'Mixed Devnet failed' }
```

The Rust recovery helper links the exact candidate libraries listed in this
build's Cargo output. All node, miner and wallet processes run in a new disposable
directory, with empty home and app-data locations, without inherited RPC settings
and with only loopback endpoints. The two nodes disable seeds and dial only each
other. Keep the network disconnected for an additional isolation check.
Use only synthetic data. The test runs real CPU mining, which can take several
minutes. It never accepts a wallet, password, address or endpoint from the caller.

## Evidence

- Start from an empty old Devnet database, mine rewards and sync a fresh candidate.
- Relay and confirm a payment in each direction using both versions of the miner
  and CLI. Compare all raw blocks including genesis, confirmed transaction IDs,
  fees, encoded proof presence, reconstructed payouts, work, supply, note roots,
  wallet addresses, history and balances. Account for all reward pool and unpaid
  miner balances down to the smallest unit.
- Recreate both wallets from their mnemonic in memory. Verify that an empty wallet
  rescan restores the original address, balances and incoming payment memo.
- Terminate only the spawned node processes. Reopen both closed databases with
  opposite node versions and then with their original versions. Compare the
  original tip, histories and accounting after both restarts.
- Alternate four runs of each version against independent copies of the same
  closed database. Measure startup to a verified Devnet RPC response, peak node
  working set, node CPU time, database bytes and wall time of a fresh CLI balance
  scan. This includes process startup, loopback I/O and polling. The results
  describe a small local chain, with no claim about Mainnet throughput, GPU
  performance, mobile battery use or worst-case recovery time.
- Extend two copies of the same chain independently. Reconnect the old node to
  the candidate's higher-work branch and recheck every block, both wallet
  histories, the note root and all accounting after the reorganization.
