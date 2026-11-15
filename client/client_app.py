"""MyIDD LAN Remote Display & Input Client (PySide6)."""

from __future__ import annotations

import json
import socket
import sys
import threading
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

from PySide6.QtCore import QEvent, QObject, QPointF, QRect, Qt, Signal
from PySide6.QtGui import QKeyEvent, QMouseEvent, QPainter, QPixmap, QWheelEvent
from PySide6.QtWidgets import (
    QApplication,
    QComboBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QMainWindow,
    QMessageBox,
    QPushButton,
    QSpinBox,
    QStatusBar,
    QVBoxLayout,
    QWidget,
)

from config_dialog import HostConfigDialog
from protocol import (
    BTN_LEFT,
    BTN_MIDDLE,
    BTN_NONE,
    BTN_RIGHT,
    BTN_X1,
    BTN_X2,
    DEFAULT_PORT,
    MOUSE_DOWN,
    MOUSE_MOVE,
    MOUSE_UP,
    MOUSE_WHEEL_H,
    MOUSE_WHEEL_V,
    MSG_CONFIG_STATE,
    MSG_DRIVER_ACTION,
    MSG_GET_CONFIG,
    MSG_HELLO,
    MSG_PONG,
    MSG_UPDATE_CONFIG,
    MSG_VIDEO_FRAME,
    MSG_WELCOME,
    discover_lan_hosts,
    pack_frame,
    pack_json_frame,
    pack_key_event,
    pack_mouse_event,
    pack_ping,
    read_frame,
    unpack_pong,
    unpack_video_frame,
)

# Comprehensive Qt.Key -> Windows Virtual-Key map (used when nativeVirtualKey is 0 or VK_PROCESSKEY 0xE5)
QT_TO_WIN_VK = {
    Qt.Key.Key_Backspace: 0x08,
    Qt.Key.Key_Tab: 0x09,
    Qt.Key.Key_Backtab: 0x09,
    Qt.Key.Key_Return: 0x0D,
    Qt.Key.Key_Enter: 0x0D,
    Qt.Key.Key_Shift: 0x10,
    Qt.Key.Key_Control: 0x11,
    Qt.Key.Key_Alt: 0x12,
    Qt.Key.Key_Pause: 0x13,
    Qt.Key.Key_CapsLock: 0x14,
    Qt.Key.Key_Escape: 0x1B,
    Qt.Key.Key_Space: 0x20,
    Qt.Key.Key_PageUp: 0x21,
    Qt.Key.Key_PageDown: 0x22,
    Qt.Key.Key_End: 0x23,
    Qt.Key.Key_Home: 0x24,
    Qt.Key.Key_Left: 0x25,
    Qt.Key.Key_Up: 0x26,
    Qt.Key.Key_Right: 0x27,
    Qt.Key.Key_Down: 0x28,
    Qt.Key.Key_Print: 0x2C,
    Qt.Key.Key_Insert: 0x2D,
    Qt.Key.Key_Delete: 0x2E,
    Qt.Key.Key_Meta: 0x5B,
    Qt.Key.Key_Menu: 0x5D,
    Qt.Key.Key_F1: 0x70,
    Qt.Key.Key_F2: 0x71,
    Qt.Key.Key_F3: 0x72,
    Qt.Key.Key_F4: 0x73,
    Qt.Key.Key_F5: 0x74,
    Qt.Key.Key_F6: 0x75,
    Qt.Key.Key_F7: 0x76,
    Qt.Key.Key_F8: 0x77,
    Qt.Key.Key_F9: 0x78,
    Qt.Key.Key_F10: 0x79,
    Qt.Key.Key_F11: 0x7A,
    Qt.Key.Key_F12: 0x7B,
    Qt.Key.Key_NumLock: 0x90,
    Qt.Key.Key_ScrollLock: 0x91,
    # US keyboard OEM keys
    Qt.Key.Key_Semicolon: 0xBA,
    Qt.Key.Key_Colon: 0xBA,
    Qt.Key.Key_Equal: 0xBB,
    Qt.Key.Key_Plus: 0xBB,
    Qt.Key.Key_Comma: 0xBC,
    Qt.Key.Key_Less: 0xBC,
    Qt.Key.Key_Minus: 0xBD,
    Qt.Key.Key_Underscore: 0xBD,
    Qt.Key.Key_Period: 0xBE,
    Qt.Key.Key_Greater: 0xBE,
    Qt.Key.Key_Slash: 0xBF,
    Qt.Key.Key_Question: 0xBF,
    Qt.Key.Key_QuoteLeft: 0xC0,
    Qt.Key.Key_AsciiTilde: 0xC0,
    Qt.Key.Key_BracketLeft: 0xDB,
    Qt.Key.Key_BraceLeft: 0xDB,
    Qt.Key.Key_Backslash: 0xDC,
    Qt.Key.Key_Bar: 0xDC,
    Qt.Key.Key_BracketRight: 0xDD,
    Qt.Key.Key_BraceRight: 0xDD,
    Qt.Key.Key_Apostrophe: 0xDE,
    Qt.Key.Key_QuoteDbl: 0xDE,
    # Shifted number row symbols -> underlying digit VK
    Qt.Key.Key_Exclam: 0x31,
    Qt.Key.Key_At: 0x32,
    Qt.Key.Key_NumberSign: 0x33,
    Qt.Key.Key_Dollar: 0x34,
    Qt.Key.Key_Percent: 0x35,
    Qt.Key.Key_AsciiCircum: 0x36,
    Qt.Key.Key_Ampersand: 0x37,
    Qt.Key.Key_Asterisk: 0x38,
    Qt.Key.Key_ParenLeft: 0x39,
    Qt.Key.Key_ParenRight: 0x30,
}

VK_PROCESSKEY = 0xE5


class ClientSession(QObject):
    """Manages the TCP connection, receive loop, and thread-safe sending."""

    connected = Signal(dict, dict)  # config, status
    disconnected = Signal(str)
    frame_received = Signal(int, int, bytes)  # width, height, jpeg_bytes
    config_updated = Signal(dict, dict, str)  # config, status, error_or_empty
    latency_updated = Signal(float)  # rtt_ms

    def __init__(self) -> None:
        super().__init__()
        self._sock: Optional[socket.socket] = None
        self._send_lock = threading.Lock()
        self._running = False
        self._thread: Optional[threading.Thread] = None

    @property
    def is_connected(self) -> bool:
        return self._running and self._sock is not None

    def connect_to_host(self, host: str, port: int, pin: str) -> None:
        self.disconnect_from_host()
        self._running = True
        self._thread = threading.Thread(
            target=self._run_loop, args=(host, port, pin), daemon=True
        )
        self._thread.start()

    def disconnect_from_host(self) -> None:
        self._running = False
        sock = self._sock
        self._sock = None
        if sock is not None:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            try:
                sock.close()
            except OSError:
                pass

    def send_raw(self, data: bytes) -> None:
        sock = self._sock
        if not self._running or sock is None:
            return
        with self._send_lock:
            try:
                sock.sendall(data)
            except OSError:
                self._running = False

    def send_mouse(self, action: int, button: int, x: float, y: float, delta: int = 0) -> None:
        self.send_raw(pack_mouse_event(action, button, x, y, delta))

    def send_key(self, is_down: bool, vk: int, scan: int = 0, flags: int = 0) -> None:
        self.send_raw(pack_key_event(is_down, vk, scan, flags))

    def request_config(self) -> None:
        self.send_raw(pack_frame(MSG_GET_CONFIG))

    def update_config(self, cfg: Dict[str, Any]) -> None:
        self.send_raw(pack_json_frame(MSG_UPDATE_CONFIG, cfg))

    def send_driver_action(
        self, action: str, extra: Optional[Dict[str, Any]] = None
    ) -> None:
        payload: Dict[str, Any] = {"action": action}
        if extra:
            payload.update(extra)
        self.send_raw(pack_json_frame(MSG_DRIVER_ACTION, payload))

    def _run_loop(self, host: str, port: int, pin: str) -> None:
        reason = "Disconnected"
        try:
            sock = socket.create_connection((host, port), timeout=5.0)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            sock.settimeout(10.0)
            self._sock = sock

            hello = pack_json_frame(
                MSG_HELLO,
                {"pin": pin, "client_name": socket.gethostname()},
            )
            sock.sendall(hello)

            msg_type, payload = read_frame(sock)
            if msg_type != MSG_WELCOME:
                raise ConnectionError(f"Unexpected handshake response: 0x{msg_type:02x}")
            welcome = json.loads(payload.decode("utf-8"))
            if not welcome.get("ok"):
                raise PermissionError(welcome.get("error") or "Authentication rejected")

            self.connected.emit(welcome.get("config", {}), welcome.get("status", {}))

            # Start lightweight ping thread for live latency stats
            threading.Thread(target=self._ping_loop, daemon=True).start()

            # Use blocking recv after handshake so a slow frame can never time out mid-frame
            # and desynchronize the stream. disconnect_from_host() shuts down the socket to unblock.
            sock.settimeout(None)
            while self._running:
                mtype, data = read_frame(sock)
                if mtype == MSG_VIDEO_FRAME:
                    w, h, _ts, jpeg = unpack_video_frame(data)
                    self.frame_received.emit(w, h, jpeg)
                elif mtype == MSG_CONFIG_STATE:
                    msg = json.loads(data.decode("utf-8"))
                    self.config_updated.emit(
                        msg.get("config", {}),
                        msg.get("status", {}),
                        msg.get("error") or "",
                    )
                elif mtype == MSG_PONG:
                    sent_ms = unpack_pong(data)
                    rtt = max(0.0, time.time() * 1000.0 - sent_ms)
                    self.latency_updated.emit(rtt)
        except Exception as exc:
            reason = str(exc)
        finally:
            self.disconnect_from_host()
            self.disconnected.emit(reason)

    def _ping_loop(self) -> None:
        while self._running:
            time.sleep(2.0)
            if not self._running:
                break
            self.send_raw(pack_ping(int(time.time() * 1000)))


