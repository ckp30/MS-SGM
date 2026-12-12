"""Minimal HTTP/2 gRPC unary transport (stdlib-only, demo-grade).

This is a small, dependency-free HTTP/2 framing implementation sufficient for a
single unary gRPC call on localhost. It is NOT a full gRPC/HTTP/2 stack.
It supports the exact flow used by this demo:
  client -> server: SETTINGS, HEADERS(POST /pkg.Service/Method), DATA(grpc frame)
  server -> client: SETTINGS, SETTINGS_ACK, HEADERS(200), DATA(grpc frame), HEADERS(trailers grpc-status)
"""
from __future__ import annotations

import socket
import struct
from typing import Callable, Dict, List, Tuple

PREFACE = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"

# Frame types
DATA = 0x0
HEADERS = 0x1
SETTINGS = 0x4
PING = 0x6
GOAWAY = 0x7
WINDOW_UPDATE = 0x8

FLAG_END_STREAM = 0x1
FLAG_END_HEADERS = 0x4
FLAG_ACK = 0x1


def _frame(ftype: int, flags: int, stream_id: int, payload: bytes) -> bytes:
    return struct.pack(">HBBI", len(payload) & 0xFFFF, (len(payload) >> 16) & 0xFF, ftype, flags)[:3] + struct.pack(">BBI", ftype, flags, stream_id & 0x7FFFFFFF) + payload
    # (fixed below)


def pack_frame(ftype: int, flags: int, stream_id: int, payload: bytes) -> bytes:
    header = struct.pack(">I", len(payload))[1:] + struct.pack(">BBI", ftype & 0xFF, flags & 0xFF, stream_id & 0x7FFFFFFF)
    return header + payload


def read_exact(conn: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("socket closed")
        buf.extend(chunk)
    return bytes(buf)


def read_frame(conn: socket.socket) -> Tuple[int, int, int, bytes]:
    hdr = read_exact(conn, 9)
    ln = struct.unpack(">I", b"\x00" + hdr[:3])[0]
    ftype = hdr[3]
    flags = hdr[4]
    stream_id = struct.unpack(">I", hdr[5:9])[0] & 0x7FFFFFFF
    payload = read_exact(conn, ln) if ln else b""
    return ftype, flags, stream_id, payload


# --- Minimal HPACK (literal without indexing, no Huffman) ---

def hpack_lit(name: str, value: str, never_index: bool = False) -> bytes:
    # 0000 0000 (no indexing) or 0001 0000 (never index) - we use 0000
    prefix = b"\x00" if not never_index else b"\x10"
    nb = name.lower().encode("utf-8")
    vb = str(value).encode("utf-8")
    return prefix + _hpack_int(len(nb), 7, 0) + nb + _hpack_int(len(vb), 7, 0) + vb


def hpack_indexed(index: int) -> bytes:
    # 1xxxxxxx
    return _hpack_int(index, 7, 0x80)


def _hpack_int(value: int, prefix_bits: int, first_byte_prefix: int) -> bytes:
    max_prefix = (1 << prefix_bits) - 1
    if value < max_prefix:
        return bytes([first_byte_prefix | value])
    out = bytearray([first_byte_prefix | max_prefix])
    value -= max_prefix
    while value >= 128:
        out.append((value % 128) + 128)
        value //= 128
    out.append(value)
    return bytes(out)


# Static table helpers (RFC 7541 Appendix A) - common gRPC headers
STATIC = {
    (":method", "POST"): 3,
    (":method", "GET"): 2,
    (":scheme", "http"): 6,
    (":scheme", "https"): 7,
    (":status", "200"): 8,
    (":status", "500"): 14,
    ("content-type", "application/grpc"): None,  # not in static table
    ("te", "trailers"): None,
}


def hpack_encode(headers: List[Tuple[str, str]]) -> bytes:
    out = bytearray()
    for k, v in headers:
        k = k.lower()
        idx = STATIC.get((k, v))
        if idx:
            out += hpack_indexed(idx)
        elif k == ":path" and v == "/":
            out += hpack_indexed(4)
        elif k == ":authority":
            # literal with indexed name (:authority = 1)
            vb = v.encode("utf-8")
            out += bytes([0x01])  # indexed name 1, literal value, no indexing? actually 0001 + 0001
            # better use literal with incremental indexing for name index 1: 01 0xxxxx? easier just literal
            out = bytearray(out[:-1])
            out += hpack_lit(k, v)
        else:
            out += hpack_lit(k, v)
    return bytes(out)


def hpack_decode(block: bytes) -> List[Tuple[str, str]]:
    # Minimal decoder for our demo: handles indexed (static table small subset)
    # and literal without indexing / never indexed / incremental indexing with literal name/value.
    static_full = {
        2: (":method", "GET"),
        3: (":method", "POST"),
        4: (":path", "/"),
        6: (":scheme", "http"),
        7: (":scheme", "https"),
        8: (":status", "200"),
        14: (":status", "500"),
    }
    headers: List[Tuple[str, str]] = []
    pos = 0
    while pos < len(block):
        b = block[pos]
        if b & 0x80:  # indexed header field
            idx, pos = _hpack_dec_int(block, pos, 7)
            if idx in static_full:
                headers.append(static_full[idx])
            else:
                headers.append((f":indexed-{idx}", ""))  # unknown static, ignore value
        elif b & 0x40:  # literal with incremental indexing
            idx, pos = _hpack_dec_int(block, pos, 6)
            if idx == 0:
                name, pos = _hpack_dec_str(block, pos)
            else:
                name = static_full.get(idx, (f":idx-{idx}", ""))[0]
            value, pos = _hpack_dec_str(block, pos)
            headers.append((name, value))
        elif b & 0x20:  # dynamic table size update
            _, pos = _hpack_dec_int(block, pos, 5)
        else:  # literal without indexing (0000) or never indexed (0001)
            idx, pos = _hpack_dec_int(block, pos, 4)
            if idx == 0:
                name, pos = _hpack_dec_str(block, pos)
            else:
                name = static_full.get(idx, (f":idx-{idx}", ""))[0]
            value, pos = _hpack_dec_str(block, pos)
            headers.append((name, value))
    return headers


def _hpack_dec_int(buf: bytes, pos: int, prefix_bits: int) -> Tuple[int, int]:
    max_prefix = (1 << prefix_bits) - 1
    first = buf[pos]
    pos += 1
    value = first & max_prefix
    if value < max_prefix:
        return value, pos
    m = 0
    while True:
        b = buf[pos]
        pos += 1
        value += (b & 0x7F) << m
        m += 7
        if not (b & 0x80):
            break
    return value, pos


def _hpack_dec_str(buf: bytes, pos: int) -> Tuple[str, int]:
    b = buf[pos]
    huffman = bool(b & 0x80)
    ln, pos = _hpack_dec_int(buf, pos, 7)
    raw = buf[pos:pos + ln]
    pos += ln
    if huffman:
        # We don't implement Huffman decoding; for demo our client won't send it.
        # Return hex marker so caller can still see something.
        return raw.hex(), pos
    return raw.decode("utf-8", errors="replace"), pos


# --- gRPC client/server ---

def grpc_unary_call(host: str, port: int, path: str, request_payload: bytes, timeout: float = 30.0) -> bytes:
    conn = socket.create_connection((host, port), timeout=timeout)
    conn.settimeout(timeout)
    try:
        conn.sendall(PREFACE)
        # SETTINGS (empty)
        conn.sendall(pack_frame(SETTINGS, 0, 0, b""))
        # WINDOW_UPDATE on connection
        conn.sendall(pack_frame(WINDOW_UPDATE, 0, 0, struct.pack(">I", 65535)))

        # Read server preface frames until we've acked settings
        settings_acked = False
        # Send client HEADERS + DATA
        req_headers = [
            (":method", "POST"),
            (":scheme", "http"),
            (":path", path),
            (":authority", f"{host}:{port}"),
            ("content-type", "application/grpc"),
            ("te", "trailers"),
            ("grpc-accept-encoding", "identity"),
            ("user-agent", "ms-sgm-grpc-lite/1.0"),
        ]
        hblock = hpack_encode(req_headers)
        conn.sendall(pack_frame(HEADERS, FLAG_END_HEADERS, 1, hblock))
        conn.sendall(pack_frame(DATA, FLAG_END_STREAM, 1, request_payload))

        # Read frames until we get response DATA + trailers
        resp_body = b""
        status = None
        trailers = {}
        response_headers = []
        got_end_stream = False
        while not got_end_stream:
            ftype, flags, stream_id, payload = read_frame(conn)
            if ftype == SETTINGS and not (flags & FLAG_ACK):
                # ACK server settings
                conn.sendall(pack_frame(SETTINGS, FLAG_ACK, 0, b""))
            elif ftype == SETTINGS and (flags & FLAG_ACK):
                settings_acked = True
            elif ftype == PING and not (flags & FLAG_ACK):
                conn.sendall(pack_frame(PING, FLAG_ACK, 0, payload))
            elif ftype == GOAWAY:
                break
            elif ftype == WINDOW_UPDATE:
                pass
            elif ftype == DATA and stream_id == 1:
                resp_body += payload
                if flags & FLAG_END_STREAM:
                    got_end_stream = True
            elif ftype == HEADERS and stream_id == 1:
                hdrs = hpack_decode(payload)
                if status is None and any(k == ":status" for k, _ in hdrs):
                    response_headers.extend(hdrs)
                else:
                    trailers.update({k: v for k, v in hdrs})
                # END_STREAM on trailers means done
                if flags & FLAG_END_STREAM:
                    got_end_stream = True
            # else ignore

        grpc_status = trailers.get("grpc-status", "0")
        grpc_message = trailers.get("grpc-message", "")
        if grpc_status != "0":
            raise RuntimeError(f"gRPC error {grpc_status}: {grpc_message}")
        return resp_body
    finally:
        try:
            conn.close()
        except Exception:
            pass


def serve_unary(host: str, port: int, handler: Callable[[str, bytes], bytes]) -> None:
    """Serve a single-connection-at-a-time gRPC unary server (demo)."""
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((host, port))
    srv.listen(5)
    print(f"[grpc-lite] listening on {host}:{port}")
    while True:
        conn, addr = srv.accept()
        try:
            _handle_conn(conn, handler)
        except ConnectionError:
            pass
        except Exception as e:
            try:
                # best-effort error response is hard here; just log
                print(f"[grpc-lite] error handling {addr}: {e}")
            except Exception:
                pass
        finally:
            try:
                conn.shutdown(socket.SHUT_RDWR)
            except Exception:
                pass
            try:
                conn.close()
            except Exception:
                pass


def _handle_conn(conn: socket.socket, handler: Callable[[str, bytes], bytes]) -> None:
    conn.settimeout(30.0)
    preface = read_exact(conn, len(PREFACE))
    if preface != PREFACE:
        raise ValueError("bad HTTP/2 preface")

    # Send server SETTINGS
    conn.sendall(pack_frame(SETTINGS, 0, 0, b""))
    client_settings_acked = False
    server_settings_acked = False

    req_headers: Dict[str, str] = {}
    req_body = b""
    stream_id = None
    got_request = False

    while not got_request:
        ftype, flags, sid, payload = read_frame(conn)
        if ftype == SETTINGS and not (flags & FLAG_ACK):
            conn.sendall(pack_frame(SETTINGS, FLAG_ACK, 0, b""))
        elif ftype == SETTINGS and (flags & FLAG_ACK):
            server_settings_acked = True
        elif ftype == PING and not (flags & FLAG_ACK):
            conn.sendall(pack_frame(PING, FLAG_ACK, 0, payload))
        elif ftype == WINDOW_UPDATE:
            pass
        elif ftype == HEADERS:
            stream_id = sid
            for k, v in hpack_decode(payload):
                req_headers[k.lower()] = v
            if flags & FLAG_END_STREAM:
                got_request = True
        elif ftype == DATA:
            stream_id = sid
            req_body += payload
            if flags & FLAG_END_STREAM:
                got_request = True
        elif ftype == GOAWAY:
            return

    path = req_headers.get(":path", "")
    print(f"[grpc-lite] request path={path} bytes={len(req_body)}")

    try:
        resp_payload = handler(path, req_body)
        # response headers
        resp_headers = [
            (":status", "200"),
            ("content-type", "application/grpc"),
            ("grpc-accept-encoding", "identity"),
        ]
        conn.sendall(pack_frame(HEADERS, FLAG_END_HEADERS, stream_id or 1, hpack_encode(resp_headers)))
        conn.sendall(pack_frame(DATA, 0, stream_id or 1, resp_payload))
        trailers = [("grpc-status", "0"), ("grpc-message", "")]
        conn.sendall(pack_frame(HEADERS, FLAG_END_HEADERS | FLAG_END_STREAM, stream_id or 1, hpack_encode(trailers)))
    except Exception as e:
        msg = str(e).replace("\n", " ")[:200]
        resp_headers = [
            (":status", "200"),
            ("content-type", "application/grpc"),
        ]
        conn.sendall(pack_frame(HEADERS, FLAG_END_HEADERS, stream_id or 1, hpack_encode(resp_headers)))
        trailers = [("grpc-status", "13"), ("grpc-message", msg)]
        conn.sendall(pack_frame(HEADERS, FLAG_END_HEADERS | FLAG_END_STREAM, stream_id or 1, hpack_encode(trailers)))
