"""Explicit hardware test: two local modules, separate Debugger bridge processes."""
import json
import subprocess
import sys
import time
from contextlib import ExitStack
from pathlib import Path
from queue import Queue
from threading import Thread


def targets(devices):
    if len(devices) != 2 or any(d["stage"] != "runtime" for d in devices):
        raise RuntimeError("Expected exactly two runtime WS73E devices")
    selected = {d["path"]: d["selector"] for d in devices}
    if (len(selected) != 2 or not all(selected)
            or len(set(selected.values())) != 2
            or not all(s.startswith(("port:", "serial:")) for s in selected.values())):
        raise RuntimeError("Expected two distinct paths and stable device selectors")
    return selected


def preflight(exe):
    result = subprocess.check_output(
        [str(exe), "list", "--json", "--no-boot"], encoding="utf8", timeout=20,
    )
    return targets(json.loads(result)["data"]["devices"])


class App:
    def __init__(self, exe, *args):
        self.process = subprocess.Popen(
            [str(exe), *(args or ["bridge"]), "--no-boot"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            encoding="utf8",
        )
        self.events = Queue()
        Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            msg = json.loads(line)
            if msg.get("event") == "summary":
                msg = {"kind": "error", "message": str(msg)}
            elif "event" in msg:
                msg = msg["data"]
            self.events.put(msg)
        self.events.put({"kind": "error", "message": "process stopped"})

    def line(self, data):
        print(data, file=self.process.stdin, flush=True)

    def send(self, cmd, **args):
        self.process.stdin.write(json.dumps(dict(cmd=cmd, **args)) + "\n")
        self.process.stdin.flush()

    def expect(self, *kinds):
        until = time.monotonic() + 25
        while True:
            event = self.events.get(timeout=max(0, until-time.monotonic()))
            if event["kind"] in ("error", "target_error"):
                raise RuntimeError(event["message"])
            if event["kind"] in kinds:
                return event

    def stop(self):
        if self.process.poll() is None:
            self.process.stdin.close()
            self.process.wait(timeout=20)


def check(exe, sle, server_index, selected):
    protocol = "SLE" if sle else "BLE"
    with ExitStack() as ctx:
        server = App(exe)
        ctx.callback(server.stop)
        client = App(exe)
        ctx.callback(client.stop)
        for app in (client, server):
            app.send("list", no_boot=True)
            if targets(app.expect("devices")["devices"]) != selected:
                raise RuntimeError("Device inventory changed since preflight")
        paths = list(selected)
        server.send("listen", local=paths[server_index], sle=sle)
        beacon = server.expect("listening")
        client_path = paths[1-server_index]
        client.send("scan", local=client_path, sle=sle)
        peer = None
        while True:
            item = client.expect("found", "done")
            if item["kind"] == "done":
                break
            if item["debugger"] and item["address"] == beacon["address"] and item["name"] == beacon["name"]:
                peer = item
        assert peer, "Did not discover the intended device"
        client.send("remote", local=client_path, sle=sle, address=peer["address"],
                    addressType=peer["addressType"], debugger=True)
        for app in (client, server):
            assert app.expect("connected")["debugger"]
        for seq, data in enumerate(("跨设备通信 📡\n".encode(), bytes(range(33)), b"\xff\0\x01"), 1):
            a, b = data.hex(), (b"reply:" + data).hex()
            client.send("send", hex=a, seq=seq)
            server.send("send", hex=b, seq=seq)
            for app, tx, rx in [(client,a,b),(server,b,a)]:
                events = [app.expect("received", "delivered") for _ in range(2)]
                assert {e["kind"]: e["hex"].lower() for e in events} == {"received":rx,"delivered":tx}
        print(f"{protocol} advertiser #{server_index}: discovery and 6 messages PASS", flush=True)


def terminal(exe, proto, selected):
    if preflight(exe) != selected:
        raise RuntimeError("Device inventory changed since preflight")
    server_key, client_key = selected.values()
    with ExitStack() as ctx:
        server = App(exe, "listen", proto, server_key, "--jsonl")
        ctx.callback(server.stop)
        beacon = server.expect("listening")
        client = App(exe, "chat", proto, client_key, "--peer", beacon["address"], "--jsonl")
        ctx.callback(client.stop)
        client.expect("connected")
        server.expect("connected")
        client.line("双向验证 📡")
        expected = "双向验证 📡".encode().hex().upper()
        assert server.expect("received")["hex"] == client.expect("delivered")["hex"] == expected
        server.line("/hex 00 ff 01")
        assert client.expect("received")["hex"] == server.expect("delivered")["hex"] == "00FF01"
        print(proto, "listen/chat PASS", flush=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run this test without Python optimization")
    executable = Path(sys.argv[1] if len(sys.argv)>1 else "target/release/ws73e").resolve()
    selected = preflight(executable)
    for proto in (True,False):
        for index in (0,1):
            check(executable, proto, index, selected)
        terminal(executable, "sle" if proto else "ble", selected)
