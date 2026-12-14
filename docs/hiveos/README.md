# Hive OS

The current [Hive OS custom miner package is 1.0.71](https://github.com/genoryn/genoryn/releases/download/v1.0.71/genoryn-1.0.71.tar.gz).
Wallet releases can ship separately. A wallet-only update needs no changes to a working
Flight Sheet. Keep the version in the URL until a newer Hive OS package is published.

## Quick start

1. In the Genoryn wallet, open Receive, choose **Short address**, press **Publish short form**
   if it is not published yet, and copy it (`gnrs1...`).
2. In Hive OS, add a wallet for coin `GNR` with that address.
3. Create a Flight Sheet, choose **Custom** and paste the following **Installation URL**.

   ```text
   https://github.com/genoryn/genoryn/releases/download/v1.0.71/genoryn-1.0.71.tar.gz
   ```

4. Set the hash algorithm to `kryptohash`, the wallet and worker template to `%WAL%`
   and the pool URL to `https://genoryn.io` or your farm's node.
5. [Verify the package](../../integrations/hiveos/README.md#safety) with the matching
   [1.0.71 checksums](https://github.com/genoryn/genoryn/releases/download/v1.0.71/SHA256SUMS)
   and [signature](https://github.com/genoryn/genoryn/releases/download/v1.0.71/SHA256SUMS.sig).
   Apply the Flight Sheet to the rig.

A farm can run one [Linux node](https://genoryn.io/full-node#linux) for all its rigs.
Use the node's private network address as the pool URL, for example `http://192.168.1.10:30334`.

[Flight Sheet settings and troubleshooting](../../integrations/hiveos/README.md) · [How rewards work](../mining/for-miners.md)

## Building and testing the package

Run these commands from the repository root in a checkout of the source version you want to test. The result is a local build. Use the signed release above for installation.

```sh
version=$(awk -F '"' '/^version = "/ {print $2; exit}' Cargo.toml)
out="target/hiveos-$version"
integrations/hiveos/build-package.sh "$version" "$out"   # builds in Ubuntu 20.04 (Docker)
integrations/hiveos/tests/run.sh                          # checks of every script
integrations/hiveos/tests/live-run.sh "$out"              # the real package on a devnet node
```

The package is built inside Ubuntu 20.04 so it runs on every Hive OS image from 20.04 on.
`h-run.sh` checks the miner's SHA-256 before every start.
