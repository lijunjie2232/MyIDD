"""Binary framed TCP protocol and UDP LAN discovery for MyIDD v1."""

from __future__ import annotations

import json
import socket
import struct
import time
from typing import Any, Dict, List, Tuple

MSG_HELLO = 0x01
MSG_WELCOME = 0x02
MSG_VIDEO_FRAME = 0x03
MSG_MOUSE_EVENT = 0x04
MSG_KEY_EVENT = 0x05
MSG_GET_CONFIG = 0x06
MSG_CONFIG_STATE = 0x07
MSG_UPDATE_CONFIG = 0x08
MSG_DRIVER_ACTION = 0x09
MSG_PING = 0x0A
MSG_PONG = 0x0B
MSG_VIDEO_FRAME_V2 = 0x0C
MSG_FRAME_ACK = 0x0D

CODEC_JPEG = 0
CODEC_H264 = 1
CODEC_H265 = 2

MOUSE_MOVE = 0
MOUSE_DOWN = 1
MOUSE_UP = 2
MOUSE_WHEEL_V = 3
MOUSE_WHEEL_H = 4

BTN_NONE = 0
BTN_LEFT = 1
BTN_RIGHT = 2
BTN_MIDDLE = 3
BTN_X1 = 4
BTN_X2 = 5

DISCOVERY_MAGIC = b"MYIDD_DISCOVER_V1"
DEFAULT_PORT = 19800
DEFAULT_DISCOVERY_PORT = 19801

_HEADER_STRUCT = struct.Struct(">BI")
_MOUSE_STRUCT = struct.Struct(">BBffi")
_KEY_STRUCT = struct.Struct(">BHHB")
_VIDEO_HDR_STRUCT = struct.Struct(">HHQ")
_VIDEO_V2_HDR_STRUCT = struct.Struct(">BBHHQ")
_PING_STRUCT = struct.Struct(">Q")


def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("Socket closed by remote host")
        buf.extend(chunk)
    return bytes(buf)


def read_frame(sock: socket.socket) -> Tuple[int, bytes]:
    hdr = recv_exact(sock, 5)
    msg_type, length = _HEADER_STRUCT.unpack(hdr)
    if length > 32 * 1024 * 1024:
        raise ValueError(f"Frame too large: {length}")
    payload = recv_exact(sock, length) if length else b""
    return msg_type, payload


def pack_frame(msg_type: int, payload: bytes = b"") -> bytes:
    return _HEADER_STRUCT.pack(msg_type, len(payload)) + payload


def pack_json_frame(msg_type: int, obj: Any) -> bytes:
    return pack_frame(msg_type, json.dumps(obj).encode("utf-8"))


def pack_mouse_event(
    action: int, button: int, x_norm: float, y_norm: float, delta: int = 0
) -> bytes:
    payload = _MOUSE_STRUCT.pack(action, button, float(x_norm), float(y_norm), int(delta))
    return pack_frame(MSG_MOUSE_EVENT, payload)


def pack_key_event(is_down: bool, vk: int, scan: int = 0, flags: int = 0) -> bytes:
    payload = _KEY_STRUCT.pack(1 if is_down else 0, vk & 0xFFFF, scan & 0xFFFF, flags & 0xFF)
    return pack_frame(MSG_KEY_EVENT, payload)


def pack_ping(ts_ms: int) -> bytes:
    return pack_frame(MSG_PING, _PING_STRUCT.pack(ts_ms))


def unpack_video_frame(payload: bytes) -> Tuple[int, int, int, bytes]:
    width, height, ts_ms = _VIDEO_HDR_STRUCT.unpack_from(payload, 0)
    return width, height, ts_ms, payload[_VIDEO_HDR_STRUCT.size :]


def unpack_video_frame_v2(payload: bytes) -> Tuple[int, int, int, int, int, bytes]:
    codec_id, flags, width, height, ts_ms = _VIDEO_V2_HDR_STRUCT.unpack_from(payload, 0)
    return codec_id, flags, width, height, ts_ms, payload[_VIDEO_V2_HDR_STRUCT.size :]


def unpack_pong(payload: bytes) -> int:
    (ts_ms,) = _PING_STRUCT.unpack_from(payload, 0)
    return ts_ms


def discover_lan_hosts(
    discovery_port: int = DEFAULT_DISCOVERY_PORT, timeout_sec: float = 0.8
) -> List[Dict[str, Any]]:
    """Broadcasts a UDP discovery packet and collects responding MyIDD hosts on the LAN."""
    found: Dict[str, Dict[str, Any]] = {}
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        sock.settimeout(0.15)
        for target in ("255.255.255.255", "127.0.0.1"):
            try:
                sock.sendto(DISCOVERY_MAGIC, (target, discovery_port))
            except OSError:
                pass

        deadline = time.monotonic() + timeout_sec
        while time.monotonic() < deadline:
            try:
                data, (ip, _) = sock.recvfrom(2048)
                info = json.loads(data.decode("utf-8"))
                info["ip"] = ip
                key = f"{ip}:{info.get('port', DEFAULT_PORT)}"
                found[key] = info
            except socket.timeout:
                continue
            except Exception:
                continue
    finally:
        sock.close()

    return list(found.values())
