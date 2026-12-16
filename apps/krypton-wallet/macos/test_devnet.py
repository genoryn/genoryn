"""Exercise actual wallet and node processes on loopback only. No mainnet keys or funds."""
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

def wait_for(check, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check():
            return
        time.sleep(.5)
    raise RuntimeError("Devnet did not reach the expected state")

def test(binaries, root):
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 32334))  # refuse to interfere with a running Devnet
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    env = dict(os.environ, APPDATA=str(root), HOME=str(root), KRYPTON_DATA_DIR=str(root / "local"))
    data = root / "GenorynKrypton/devnet"
    data.mkdir(parents=True, mode=0o700)
    url = f"http://127.0.0.1:{port}"
    settings = dict(nodes=[url], mode="full", full_default_applied=True,
                    accept_peers=False, portmap=False, auto_update=False, auto_update_chosen=True)
    (data / "wallet-settings.json").write_text(json.dumps(settings))
    http = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    def reference():
        try:
            with http.open(url + "/v1/info", timeout=2) as response:
                return json.load(response)["network"] == "devnet"
        except OSError:
            return False
    def start(name, *args):
        return subprocess.Popen([str(binaries / name), "--network", "devnet", *args],
                                env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
    remote = start("kryptond", "--rpc", f"127.0.0.1:{port}", "--no-listen", "--no-seeds",
                   "--data-dir", str(root / "reference"))
    wallet = None
    try:
        wait_for(reference, 20)
        wallet = start("krypton-wallet", "--no-browser")
        instance = data / "wallet-instance.url"
        wait_for(lambda: instance.is_file() and instance.stat().st_size, 20)
        base, key = instance.read_text().strip().split("/#")
        assert base.startswith("http://127.0.0.1:")
        def api(path, body=None):
            req = urllib.request.Request(base+"/api/"+path,
                  data=None if body is None else json.dumps(body).encode(),
                  headers={"X-Token":key, "Content-Type":"application/json"})
            with http.open(req, timeout=20) as response:
                return json.load(response)
        assert api("state")["network"] == "devnet"
        assert api("state")["wallet_source"] == "light"
        api("create", {"password":secrets.token_urlsafe(32)})
        state=api("state")
        identity=state["address"]
        assert identity and state["settings"]["mode"] == "full"
        print("Devnet: Full enabled, Light while waiting for a verified anchor.",flush=True)
        def at(mode):
            state=api("state")
            assert state["address"] == identity and state["settings"]["mode"] == "full"
            return state["wallet_source"] == mode and state["wallet_ready"]
        wait_for(lambda: at("local"))
        print("Devnet: local after verified agreement.",flush=True)
        # Only stop the child of the wallet started above. Its watchdog should
        # restart it without user involvement or repeating a payment.
        children=subprocess.check_output(["pgrep","-P",str(wallet.pid),"-x","kryptond"],text=True).split()
        assert len(children) == 1
        os.kill(int(children[0]), 15)
        wait_for(lambda: at("light"),15)
        print("Devnet: Light after disconnect, verified wallet still ready.",flush=True)
        wait_for(lambda: at("local"),85)
        assert not api("history")["items"]
        print("Devnet: local again after restart, same address and history.",flush=True)
        api("quit",{})
        wallet.wait(timeout=20)
        assert wallet.returncode == 0
    finally:
        for proc in (wallet,remote):
            if proc is not None and proc.poll() is None:
                os.killpg(proc.pid,15)
                proc.wait(timeout=10)

if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        test(Path(sys.argv[1]).resolve(),Path(tmp))
