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


class RemoteScreenWidget(QWidget):
    """Displays remote desktop frames and forwards mouse/keyboard input."""

    def __init__(self, session: ClientSession, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._session = session
        self._pixmap: Optional[QPixmap] = None
        self._draw_rect = QRect()
        self._last_move_ts = 0.0
        self._pressed_keys: set[tuple[int, int, int]] = set()
        self.setMouseTracking(True)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        # Disable local IME composition so raw physical keys go straight to keyPressEvent
        # instead of being swallowed or turned into VK_PROCESSKEY (0xE5).
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.setStyleSheet("background-color: #0e1117;")

    def update_frame(self, jpeg_bytes: bytes) -> None:
        pm = QPixmap()
        if pm.loadFromData(jpeg_bytes, "JPG"):
            self._pixmap = pm
            self.update()

    def clear_frame(self) -> None:
        self._pixmap = None
        self.update()

    def paintEvent(self, _event) -> None:  # noqa: N802
        painter = QPainter(self)
        painter.fillRect(self.rect(), Qt.GlobalColor.black)

        if self._pixmap is None or self._pixmap.isNull():
            painter.setPen(Qt.GlobalColor.gray)
            painter.drawText(
                self.rect(),
                Qt.AlignmentFlag.AlignCenter,
                "Not connected.\nEnter Host IP (or click Scan LAN) and press Connect.",
            )
            self._draw_rect = QRect()
            return

        scaled = self._pixmap.scaled(
            self.size(),
            Qt.AspectRatioMode.KeepAspectRatio,
            Qt.TransformationMode.SmoothTransformation,
        )
        x = (self.width() - scaled.width()) // 2
        y = (self.height() - scaled.height()) // 2
        self._draw_rect = QRect(x, y, scaled.width(), scaled.height())
        painter.drawPixmap(self._draw_rect, scaled)

    def _map_pos(self, pos: QPointF) -> Optional[tuple[float, float]]:
        r = self._draw_rect
        if r.width() <= 1 or r.height() <= 1:
            return None
        nx = (pos.x() - r.x()) / r.width()
        ny = (pos.y() - r.y()) / r.height()
        if nx < 0.0 or nx > 1.0 or ny < 0.0 or ny > 1.0:
            return None
        return (nx, ny)

    @staticmethod
    def _qt_btn(btn: Qt.MouseButton) -> int:
        if btn == Qt.MouseButton.LeftButton:
            return BTN_LEFT
        if btn == Qt.MouseButton.RightButton:
            return BTN_RIGHT
        if btn == Qt.MouseButton.MiddleButton:
            return BTN_MIDDLE
        if btn == Qt.MouseButton.BackButton:
            return BTN_X1
        if btn == Qt.MouseButton.ForwardButton:
            return BTN_X2
        return BTN_NONE

    def mouseMoveEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if not self._session.is_connected:
            return
        now = time.monotonic()
        if now - self._last_move_ts < 0.008:  # ~120 Hz cap
            return
        mapped = self._map_pos(event.position())
        if mapped:
            self._last_move_ts = now
            self._session.send_mouse(MOUSE_MOVE, BTN_NONE, mapped[0], mapped[1])

    def mousePressEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        self.setFocus()
        if not self._session.is_connected:
            return
        mapped = self._map_pos(event.position())
        if mapped:
            self._session.send_mouse(
                MOUSE_DOWN, self._qt_btn(event.button()), mapped[0], mapped[1]
            )

    def mouseReleaseEvent(self, event: QMouseEvent) -> None:  # noqa: N802
        if not self._session.is_connected:
            return
        mapped = self._map_pos(event.position())
        if mapped:
            self._session.send_mouse(
                MOUSE_UP, self._qt_btn(event.button()), mapped[0], mapped[1]
            )

    def wheelEvent(self, event: QWheelEvent) -> None:  # noqa: N802
        if not self._session.is_connected:
            return
        mapped = self._map_pos(event.position())
        if not mapped:
            return
        delta_y = event.angleDelta().y()
        delta_x = event.angleDelta().x()
        if delta_y != 0:
            self._session.send_mouse(MOUSE_WHEEL_V, BTN_NONE, mapped[0], mapped[1], delta_y)
        if delta_x != 0:
            self._session.send_mouse(MOUSE_WHEEL_H, BTN_NONE, mapped[0], mapped[1], delta_x)

    def enterEvent(self, event) -> None:  # noqa: N802
        if self._session.is_connected and self.window().isActiveWindow():
            self.setFocus(Qt.FocusReason.MouseFocusReason)
        super().enterEvent(event)

    def focusOutEvent(self, event) -> None:  # noqa: N802
        # Release any held keys so modifiers (Ctrl/Alt/Shift) never stick on the remote host
        if self._session.is_connected and self._pressed_keys:
            for vk, scan, flags in list(self._pressed_keys):
                self._session.send_key(False, vk, scan, flags)
            self._pressed_keys.clear()
        super().focusOutEvent(event)

    def event(self, event: QEvent) -> bool:
        # Capture Tab / Shift+Tab / ShortcutOverride instead of moving Qt widget focus when connected
        if self._session.is_connected:
            etype = event.type()
            if etype == QEvent.Type.ShortcutOverride:
                event.accept()
                return True
            if etype in (QEvent.Type.KeyPress, QEvent.Type.KeyRelease):
                ke = event  # type: ignore[assignment]
                if isinstance(ke, QKeyEvent) and ke.key() in (
                    Qt.Key.Key_Tab,
                    Qt.Key.Key_Backtab,
                ):
                    self._forward_key(ke, etype == QEvent.Type.KeyPress)
                    return True
        return super().event(event)

    def keyPressEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        if event.key() == Qt.Key.Key_F11:
            win = self.window()
            if win.isFullScreen():
                win.showNormal()
            else:
                win.showFullScreen()
            return
        if self._session.is_connected:
            self._forward_key(event, True)
            event.accept()

    def keyReleaseEvent(self, event: QKeyEvent) -> None:  # noqa: N802
        if event.key() == Qt.Key.Key_F11:
            return
        if self._session.is_connected:
            self._forward_key(event, False)
            event.accept()

    def _forward_key(self, event: QKeyEvent, is_down: bool) -> None:
        raw_vk = int(event.nativeVirtualKey())
        raw_scan = int(event.nativeScanCode())
        vk = 0 if raw_vk in (0, VK_PROCESSKEY) else raw_vk
        scan = raw_scan & 0xFF
        flags = 1 if (raw_scan & 0xFF00) != 0 else 0

        if vk == 0:
            qt_key = event.key()
            if 0x30 <= qt_key <= 0x39 or 0x41 <= qt_key <= 0x5A:
                vk = qt_key
            else:
                vk = QT_TO_WIN_VK.get(qt_key, 0)

        if vk != 0 or scan != 0:
            key_tuple = (vk, scan, flags)
            if is_down:
                self._pressed_keys.add(key_tuple)
            else:
                self._pressed_keys.discard(key_tuple)
            self._session.send_key(is_down, vk, scan, flags)


CLIENT_SETTINGS_PATH = Path(__file__).resolve().parent / "client_settings.json"


def load_client_settings(path: Path = CLIENT_SETTINGS_PATH) -> Dict[str, Any]:
    defaults: Dict[str, Any] = {
        "host": "127.0.0.1",
        "port": DEFAULT_PORT,
        "pin": "",
        "recent_hosts": [],
        "window_width": 1280,
        "window_height": 780,
        "maximized": False,
    }
    try:
        if path.exists():
            data = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                defaults.update(data)
    except Exception:
        pass
    return defaults


def save_client_settings(settings: Dict[str, Any], path: Path = CLIENT_SETTINGS_PATH) -> None:
    try:
        path.write_text(json.dumps(settings, indent=2), encoding="utf-8")
    except Exception:
        pass


