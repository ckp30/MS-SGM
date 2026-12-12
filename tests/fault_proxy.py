#!/usr/bin/env python3
"""
Minimal 1-bit fault-injection TCP proxy for Acceptance Criterion #3.

Usage:
  python3 tests/fault_proxy.py --listen 9001 --target 127.0.0.1:9000 --flip-offset 128

It forwards bytes bidirectionally and flips exactly 1 bit in the first forwarded
payload chunk at `--flip-offset` (byte index) bit 0. This simulates a malicious
adversary tampering with a streaming packet.

NOTE: For real validation, pair this with the two-party EMP run and measure
fail-stop latency.
"""
import argparse
import socket
import threading


def pipe(src, dst, flip=False, flip_offset=0):
    flipped = False
    try:
        while True:
            data = src.recv(65536)
            if not data:
                break
            buf = bytearray(data)
            if flip and not flipped and len(buf) > flip_offset:
                buf[flip_offset] ^= 0x01  # flip 1 bit
                flipped = True
                print(f"[proxy] flipped 1 bit at byte offset {flip_offset}")
            dst.sendall(buf)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--listen", type=int, default=9001)
    ap.add_argument("--target", default="127.0.0.1:9000")
    ap.add_argument("--flip-offset", type=int, default=128)
    args = ap.parse_args()
    host, port_s = args.target.rsplit(":", 1)
    port = int(port_s)

    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", args.listen))
    srv.listen(1)
    print(f"[proxy] listening on 127.0.0.1:{args.listen} -> {host}:{port}")
    client, addr = srv.accept()
    print(f"[proxy] accepted {addr}")
    upstream = socket.create_connection((host, port))

    t1 = threading.Thread(target=pipe, args=(client, upstream, True, args.flip_offset), daemon=True)
    t2 = threading.Thread(target=pipe, args=(upstream, client, False, 0), daemon=True)
    t1.start()
    t2.start()
    t1.join()
    t2.join()


if __name__ == "__main__":
    main()
