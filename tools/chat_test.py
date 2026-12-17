"""Tries the chat of the in-game menu against the game server PSP-Connect starts, without a PSP:
two pretended PSPs log in, join one ad hoc group, and write to each other.

    python tools/chat_test.py                 (after "build.ps1 pc", which builds out/server)

The server is started from a copy of out/server with the settings the app writes for it (read
out of pc/app/src/server.rs), on ports of its own, so that a running PSP-Connect is not in the
way. Then the same once more with the chat switched off, as PSP-Connect had it up to 0.2.0:
the server then answers "Chat is disabled" and passes nothing on.

Standard library only. The lobby protocol is aemu's (PRO online's) adhocctl protocol, version 1:
see lobby_test.py; a chat message from a PSP is 65 bytes (opcode 7, 64-byte message), one for a
PSP 193 bytes (opcode 7, 64-byte message, 128-byte nickname of who wrote it)."""

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

OPCODE_LOGIN = 1
OPCODE_CONNECT = 2
OPCODE_CHAT = 7
# How long each kind of packet for a PSP is, by its first byte.
TO_PSP = {2: 139, 3: 5, 4: 15, 5: 1, 6: 7, 7: 193}
PORTS = {"adhocctl_port": 27412, "port": 27413, "http_status_server_port": 8988}


def field(data):
    return data.split(b"\0", 1)[0].decode("utf-8", "replace")


class Psp:
    def __init__(self, port, name, game, room):
        self.name = name
        self.held = b""
        mac = bytes([0x02]) + os.urandom(5)
        self.s = socket.create_connection(("127.0.0.1", port), timeout=5)
        self.s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.s.sendall(bytes([OPCODE_LOGIN]) + mac + name.encode().ljust(128, b"\0") + game.encode().ljust(9, b"\0"))
        time.sleep(0.3)
        self.s.sendall(bytes([OPCODE_CONNECT]) + room.encode().ljust(8, b"\0"))

    def say(self, text):
        self.s.sendall(bytes([OPCODE_CHAT]) + text.encode()[:63].ljust(64, b"\0"))

    def heard(self, seconds):
        """What was written to this PSP in the next `seconds`, as (who, text)."""
        lines = []
        end = time.time() + seconds
        while time.time() < end:
            self.s.settimeout(max(0.05, end - time.time()))
            try:
                data = self.s.recv(4096)
            except socket.timeout:
                break
            if not data:
                raise SystemExit(f"{self.name}: the server closed the connection")
            self.held += data
            while self.held:
                size = TO_PSP.get(self.held[0])
                if size is None:
                    raise SystemExit(f"{self.name}: the server sent a packet of an unknown kind ({self.held[0]})")
                if len(self.held) < size:
                    break
                packet, self.held = self.held[:size], self.held[size:]
                if packet[0] == OPCODE_CHAT:
                    lines.append((field(packet[65:]), field(packet[1:65])))
        return lines


def settings(server_rs, chat):
    text = open(server_rs, encoding="utf-8").read()
    found = re.search(r'const CONFIG_JSON: &str = r#"(.*?)"#;', text, re.S)
    if not found:
        raise SystemExit(f"no CONFIG_JSON in {server_rs}")
    config = json.loads(found.group(1))
    config.update(PORTS)
    if chat is not None:
        config["adhocctl_enable_chat"] = chat
    return config


def conversation(server_dir, config):
    """Starts the server with `config` and has two PSPs write; what each of them was sent."""
    work = tempfile.mkdtemp(prefix="pspconnect-chat-")
    server = None
    try:
        folder = os.path.join(work, "server")
        shutil.copytree(server_dir, folder)
        with open(os.path.join(folder, "config.json"), "w", encoding="utf-8") as f:
            json.dump(config, f)
        log = open(os.path.join(work, "server.log"), "w")
        server = subprocess.Popen([os.path.join(folder, "aemu_postoffice.exe")], cwd=folder,
                                  stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        port = config["adhocctl_port"]
        deadline = time.time() + 10
        while True:
            if server.poll() is not None:
                raise SystemExit(f"the server ended at once; its log: {os.path.join(work, 'server.log')}")
            try:
                socket.create_connection(("127.0.0.1", port), timeout=0.2).close()
                break
            except OSError:
                if time.time() > deadline:
                    raise SystemExit("the server did not start listening")
                time.sleep(0.1)

        a = Psp(port, "MAHIR", "ULUS10579", "PSPCROOM")
        b = Psp(port, "NOVA", "ULUS10579", "PSPCROOM")
        time.sleep(0.7)
        a.heard(0.3)
        b.heard(0.3)
        # Two messages as far apart as someone writing on a PSP at their fastest, then an answer
        a.say("READY WHEN YOU ARE")
        time.sleep(0.4)
        a.say("OK?")
        time.sleep(0.4)
        b.say("GIVE ME A SEC")
        to_a = a.heard(1.0)
        to_b = b.heard(0.5)
        a.s.close()
        b.s.close()
        return to_a, to_b
    finally:
        if server is not None:
            server.kill()
            server.wait()
            log.close()
        shutil.rmtree(work, ignore_errors=True)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.dirname(here)
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--server-dir", default=os.path.join(root, "out", "server"))
    ap.add_argument("--settings", default=os.path.join(root, "pc", "app", "src", "server.rs"))
    a = ap.parse_args()
    if not os.path.isfile(os.path.join(a.server_dir, "aemu_postoffice.exe")):
        raise SystemExit(f"no game server in {a.server_dir}: build it first (build.ps1 pc)")

    failed = False

    def check(what, got, want):
        nonlocal failed
        ok = got == want
        failed |= not ok
        print(f"  {'ok  ' if ok else 'FAIL'}  {what}: {got}" + ("" if ok else f"  (expected {want})"), flush=True)

    print("With the app's settings:", flush=True)
    to_a, to_b = conversation(a.server_dir, settings(a.settings, None))
    check("NOVA was sent", to_b, [("MAHIR", "READY WHEN YOU ARE"), ("MAHIR", "OK?")])
    check("MAHIR was sent", to_a, [("NOVA", "GIVE ME A SEC")])

    print("With the chat switched off (as up to 0.2.0):", flush=True)
    to_a, to_b = conversation(a.server_dir, settings(a.settings, False))
    check("NOVA was sent", to_b, [("Server", "Chat is disabled")])
    check("MAHIR was sent", to_a, [("Server", "Chat is disabled"), ("Server", "Chat is disabled")])
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
