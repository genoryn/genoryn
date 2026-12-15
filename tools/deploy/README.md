# Website and Talks deployment

`targeted.py` prepares immutable bundles under `target/deploy`. Preparation does not
contact the server. It refuses protocol, node, miner and existing wallet-engine source
changes relative to the reviewed release. Talks allows uncommitted changes only in the two static interface files. Backend changes require an exact reviewed set of old and new source hashes, including dependency manifests. The build runs offline with the locked dependencies.

```powershell
python tools/deploy/targeted.py preflight
python tools/deploy/targeted.py prepare site
python tools/deploy/targeted.py prepare talks
python -m unittest discover -s tools/deploy -p 'test_*.py'
```

Prepare the website again after the final signed release links and checksums are built.
Each output includes `bundle.json`, checksummed payload and an exact copy of the helper.
Review these before the separate deployment action:

```powershell
python tools/deploy/targeted.py execute target/deploy/<prepared-id>
```

Deployment takes an exclusive server lock and checks the reviewed node PID and binary
hash before any change. It preserves the node process, configuration and data. A stale
node baseline aborts; inspect it before deliberately passing updated identity arguments.

The website exchanges complete directories atomically and retains a dated backup. Talks
builds in a fresh directory with the locked dependencies available offline, confirms all
unchanged backend sources against the server, then replaces only the Talks executable
and restarts only `genoryn-talks`. No Caddy configuration, systemd unit, environment file
or database is changed. Failed health/content checks roll back automatically. Successful
checks require exact served asset bytes and unchanged node PID, start time and binary.
All staging and backup directories remain for review; the helper performs no cleanup.
