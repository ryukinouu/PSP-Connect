"""Pretends to be a PSP in an aemu ad hoc lobby, to test a game server (or the path to one)
without a PSP: logs in as PLAYER playing GAME, joins ad hoc group ROOM, keeps the lobby
connection alive for SECONDS, then leaves.

    python tools/lobby_test.py --port 27312 --name PlayerA --game ULUS10579 --room PSPCROOM --seconds 20

Standard library only. The lobby protocol is aemu's (PRO online's) adhocctl protocol, version 1:
a 144-byte login (opcode 1, MAC, 128-byte nickname, 9-character product code), a 9-byte connect
to a group (opcode 2, 8-byte group name), and 1-byte pings (opcode 0)."""

import argparse
import os
import socket
import sys
import time

OPCODE_PING = 0
OPCODE_LOGIN = 1
OPCODE_CONNECT = 2


def login_packet(mac, name, game):
    return (bytes([OPCODE_LOGIN]) + mac + name.encode()[:127].ljust(128, b"\0")
            + game.encode()[:9].ljust(9, b"\0"))


def connect_packet(room):
    return bytes([OPCODE_CONNECT]) + room.encode()[:8].ljust(8, b"\0")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=27312)
    ap.add_argument("--name", default="PlayerA")
    ap.add_argument("--game", default="ULUS10579")
    ap.add_argument("--room", default="PSPCROOM")
    ap.add_argument("--seconds", type=float, default=20)
    a = ap.parse_args()

    # A locally administered, unicast MAC.
    mac = bytes([0x02]) + os.urandom(5)
    s = socket.create_connection((a.host, a.port), timeout=5)
    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    s.sendall(login_packet(mac, a.name, a.game))
    time.sleep(0.3)
    s.sendall(connect_packet(a.room))
    print(f"{a.name}: logged in to {a.host}:{a.port} playing {a.game}, joined {a.room}", flush=True)
    s.settimeout(0.5)
    end = time.time() + a.seconds
    got = 0
    while time.time() < end:
        try:
            data = s.recv(4096)
            if not data:
                print(f"{a.name}: the server closed the connection", flush=True)
                return 1
            got += len(data)
        except socket.timeout:
            pass
        try:
            s.sendall(bytes([OPCODE_PING]))
        except OSError as e:
            print(f"{a.name}: lost the server: {e}", flush=True)
            return 1
        time.sleep(1)
    s.close()
    print(f"{a.name}: left after {a.seconds:g} s ({got} bytes from the server)", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
