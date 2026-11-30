"""MyIDD LAN Remote Display & Input Client (PySide6)."""

from __future__ import annotations

import json
import socket
import sys
import threading
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

from PySide6.QtCore import QEvent, QObject, QPointF, QRect, Qt, QTimer, Signal
from PySide6.QtGui import QImage, QKeyEvent, QMouseEvent, QPainter, QPixmap, QWheelEvent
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
    CODEC_JPEG,
    DEFAULT_DISCOVERY_PORT,
    DEFAULT_PORT,
    MOUSE_DOWN,
    MOUSE_MOVE,
    MOUSE_UP,
    MOUSE_WHEEL_H,
    MOUSE_WHEEL_V,
    MSG_CONFIG_STATE,
    MSG_DRIVER_ACTION,
    MSG_FRAME_ACK,
    MSG_GET_CONFIG,
    MSG_HELLO,
    MSG_PONG,
    MSG_UPDATE_CONFIG,
    MSG_VIDEO_FRAME,
    MSG_VIDEO_FRAME_V2,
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
    unpack_video_frame_v2,
)
from video_decoder import HardwareVideoDecoder, supported_codecs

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
    frame_ready = Signal()  # coalesced signal: UI reads latest frame via take_latest_frame()
    config_updated = Signal(dict, dict, str)  # config, status, error_or_empty
    latency_updated = Signal(float)  # rtt_ms

    def __init__(self) -> None:
        super().__init__()
        self._sock: Optional[socket.socket] = None
        self._send_lock = threading.Lock()
        self._frame_lock = threading.Lock()
        self._latest_frame: Optional[tuple[QImage, int, int, str, float]] = None
        self._pending_frames = 0
        self._pending_bytes = 0
        self._frame_notified = False
        self._running = False
        self._thread: Optional[threading.Thread] = None
        self._preferred_decoder = "auto"
        self._ping_interval_sec = 2.0

    def _publish_frame(
        self, img: QImage, w: int, h: int, byte_len: int, label: str, decode_ms: float
    ) -> None:
        should_emit = False
        with self._frame_lock:
            self._latest_frame = (img, w, h, label, decode_ms)
            self._pending_frames += 1
            self._pending_bytes += byte_len
            if not self._frame_notified:
                self._frame_notified = True
                should_emit = True
        if should_emit:
            self.frame_ready.emit()

    def take_latest_frame(self) -> Optional[tuple[QImage, int, int, int, int, str, float]]:
        with self._frame_lock:
            self._frame_notified = False
            if self._latest_frame is None:
                return None
            img, w, h, label, decode_ms = self._latest_frame
            frames = self._pending_frames
            nbytes = self._pending_bytes
            self._latest_frame = None
            self._pending_frames = 0
            self._pending_bytes = 0
            return (img, w, h, frames, nbytes, label, decode_ms)

    def set_client_options(self, decoder_backend: str, ping_interval_sec: float) -> None:
        self._preferred_decoder = decoder_backend or "auto"
        self._ping_interval_sec = max(0.5, min(30.0, float(ping_interval_sec)))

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
            try:
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 128 * 1024)
            except OSError:
                pass
            sock.settimeout(10.0)
            self._sock = sock

            hello = pack_json_frame(
                MSG_HELLO,
                {
                    "pin": pin,
                    "client_name": socket.gethostname(),
                    "supported_codecs": supported_codecs(),
                    "flow_control": True,
                },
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

            ack_frame = pack_frame(MSG_FRAME_ACK)
            decoder = HardwareVideoDecoder(self._preferred_decoder)
            try:
                # Use blocking recv after handshake so a slow frame can never time out mid-frame
                # and desynchronize the stream. disconnect_from_host() shuts down the socket to unblock.
                sock.settimeout(None)
                while self._running:
                    decoder.set_preferred_backend(self._preferred_decoder)
                    mtype, data = read_frame(sock)
                    if mtype == MSG_VIDEO_FRAME:
                        w, h, _ts, jpeg = unpack_video_frame(data)
                        t0 = time.perf_counter()
                        img = decoder.decode(CODEC_JPEG, jpeg)
                        dec_ms = (time.perf_counter() - t0) * 1000.0
                        self.send_raw(ack_frame)
                        if img is not None:
                            self._publish_frame(img, w, h, len(jpeg), decoder.backend_label, dec_ms)
                    elif mtype == MSG_VIDEO_FRAME_V2:
                        codec_id, _flags, w, h, _ts, payload_bytes = unpack_video_frame_v2(data)
                        t0 = time.perf_counter()
                        img = decoder.decode(codec_id, payload_bytes)
                        dec_ms = (time.perf_counter() - t0) * 1000.0
                        self.send_raw(ack_frame)
                        if img is not None:
                            self._publish_frame(
                                img, w, h, len(payload_bytes), decoder.backend_label, dec_ms
                            )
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
            finally:
                decoder.reset()
        except Exception as exc:
            reason = str(exc)
        finally:
            self.disconnect_from_host()
            self.disconnected.emit(reason)

    def _ping_loop(self) -> None:
        while self._running:
            time.sleep(self._ping_interval_sec)
            if not self._running:
                break
            self.send_raw(pack_ping(int(time.time() * 1000)))


class RemoteScreenWidget(QWidget):
    """Displays remote desktop frames and forwards mouse/keyboard input."""

    def __init__(self, session: ClientSession, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._session = session
        self._image: Optional[QImage] = None
        self._draw_rect = QRect()
        self._last_move_ts = 0.0
        self._mouse_min_interval = 1.0 / 120.0
        self._fit_mode = "keep_aspect"
        self._smooth_scaling = True
        self._pressed_keys: set[tuple[int, int, int]] = set()
        self.setMouseTracking(True)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        # Disable local IME composition so raw physical keys go straight to keyPressEvent
        # instead of being swallowed or turned into VK_PROCESSKEY (0xE5).
        self.setAttribute(Qt.WidgetAttribute.WA_InputMethodEnabled, False)
        self.setStyleSheet("background-color: #0e1117;")

    def set_render_options(
        self, fit_mode: str, smooth_scaling: bool, mouse_rate_hz: int
    ) -> None:
        self._fit_mode = fit_mode if fit_mode in ("keep_aspect", "stretch", "native_1to1") else "keep_aspect"
        self._smooth_scaling = bool(smooth_scaling)
        rate = max(30, min(240, int(mouse_rate_hz)))
        self._mouse_min_interval = 1.0 / float(rate)
        self.update()

    def update_image(self, image: QImage) -> None:
        if not image.isNull():
            self._image = image
            self.update()

    def clear_frame(self) -> None:
        self._image = None
        self.update()

    def paintEvent(self, _event) -> None:  # noqa: N802
        painter = QPainter(self)
        painter.fillRect(self.rect(), Qt.GlobalColor.black)

        if self._image is None or self._image.isNull():
            painter.setPen(Qt.GlobalColor.gray)
            painter.drawText(
                self.rect(),
                Qt.AlignmentFlag.AlignCenter,
                "Not connected.\nEnter Host IP (or click Scan LAN) and press Connect.",
            )
            self._draw_rect = QRect()
            return

        iw = self._image.width()
        ih = self._image.height()
        ww = self.width()
        wh = self.height()

        if self._fit_mode == "stretch":
            dw, dh = ww, wh
        elif self._fit_mode == "native_1to1":
            dw, dh = iw, ih
        else:
            scale = min(ww / max(iw, 1), wh / max(ih, 1))
            dw = max(1, int(round(iw * scale)))
            dh = max(1, int(round(ih * scale)))

        x = (ww - dw) // 2
        y = (wh - dh) // 2
        self._draw_rect = QRect(x, y, dw, dh)
        painter.setRenderHint(
            QPainter.RenderHint.SmoothPixmapTransform,
            self._smooth_scaling and (dw != iw or dh != ih),
        )
        painter.drawImage(self._draw_rect, self._image)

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
        if now - self._last_move_ts < self._mouse_min_interval:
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
        "decoder_backend": "auto",
        "fit_mode": "keep_aspect",
        "smooth_scaling": True,
        "mouse_rate_hz": 120,
        "ping_interval_sec": 2,
        "discovery_port": DEFAULT_DISCOVERY_PORT,
        "auto_reconnect": False,
        "show_stats": True,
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


class MainWindow(QMainWindow):
    def __init__(self, settings_path: Path = CLIENT_SETTINGS_PATH) -> None:
        super().__init__()
        self.setWindowTitle("MyIDD Client — LAN Remote Display & Control")
        self._settings_path = settings_path
        self._settings = load_client_settings(self._settings_path)
        self._loading_settings = True

        self.resize(
            int(self._settings.get("window_width", 1280)),
            int(self._settings.get("window_height", 780)),
        )
        if self._settings.get("maximized"):
            self.setWindowState(self.windowState() | Qt.WindowState.WindowMaximized)

        self.session = ClientSession()
        self.server_config: Dict[str, Any] = {}
        self.server_status: Dict[str, Any] = {}
        self.config_dialog: Optional[HostConfigDialog] = None

        self._fps_count = 0
        self._fps_bytes = 0
        self._fps_last_ts = time.monotonic()
        self._last_rtt_ms = 0.0
        self._last_res = ""
        self._user_disconnected = False
        self._reconnect_timer = QTimer(self)
        self._reconnect_timer.setSingleShot(True)
        self._reconnect_timer.timeout.connect(self._attempt_reconnect)

        self._build_ui()
        self._apply_saved_settings()
        self._apply_client_preferences()
        self._loading_settings = False
        self._wire_signals()

    def _build_ui(self) -> None:
        central = QWidget()
        layout = QVBoxLayout(central)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(0)

        # Top connection & control bar
        bar = QWidget()
        bar.setStyleSheet("background: #161b22; color: #e6edf3; padding: 6px;")
        bar_layout = QHBoxLayout(bar)
        bar_layout.setContentsMargins(8, 6, 8, 6)

        self.lan_combo = QComboBox()
        self.lan_combo.setMinimumWidth(190)
        self.lan_combo.addItem("Discovered LAN Hosts...", None)
        self.lan_combo.currentIndexChanged.connect(self._on_lan_host_selected)

        self.scan_btn = QPushButton("Scan LAN")
        self.scan_btn.clicked.connect(self._scan_lan)

        self.host_edit = QLineEdit("127.0.0.1")
        self.host_edit.setPlaceholderText("Host IP")
        self.host_edit.setFixedWidth(135)

        self.port_spin = QSpinBox()
        self.port_spin.setRange(1, 65535)
        self.port_spin.setValue(DEFAULT_PORT)
        self.port_spin.setFixedWidth(72)

        self.pin_edit = QLineEdit()
        self.pin_edit.setPlaceholderText("PIN (optional)")
        self.pin_edit.setEchoMode(QLineEdit.EchoMode.Password)
        self.pin_edit.setFixedWidth(100)

        self.connect_btn = QPushButton("Connect")
        self.connect_btn.setStyleSheet(
            "background: #238636; color: white; font-weight: bold; padding: 4px 12px;"
        )
        self.connect_btn.clicked.connect(self._toggle_connect)

        self.config_btn = QPushButton("Settings")
        self.config_btn.setToolTip("Configure Server, Virtual Display Driver, and Client Preferences")
        self.config_btn.clicked.connect(self._open_config_dialog)

        self.cad_btn = QPushButton("Ctrl+Alt+Del")
        self.cad_btn.setEnabled(False)
        self.cad_btn.setToolTip("Send Windows Secure Attention Sequence (Ctrl+Alt+Del) to unlock login screen")
        self.cad_btn.clicked.connect(lambda: self.session.send_driver_action("send_cad"))

        self.fullscreen_btn = QPushButton("Fullscreen (F11)")
        self.fullscreen_btn.clicked.connect(
            lambda: self.showNormal() if self.isFullScreen() else self.showFullScreen()
        )

        # Keep toolbar buttons from stealing keyboard focus away from the remote screen
        for btn in (
            self.lan_combo,
            self.scan_btn,
            self.connect_btn,
            self.config_btn,
            self.cad_btn,
            self.fullscreen_btn,
        ):
            btn.setFocusPolicy(Qt.FocusPolicy.NoFocus)

        self.stats_label = QLabel("Idle")
        self.stats_label.setStyleSheet("color: #8b949e; padding-left: 8px;")

        for w in (
            self.lan_combo,
            self.scan_btn,
            QLabel("Host:"),
            self.host_edit,
            QLabel("Port:"),
            self.port_spin,
            self.pin_edit,
            self.connect_btn,
            self.config_btn,
            self.cad_btn,
            self.fullscreen_btn,
        ):
            bar_layout.addWidget(w)
        bar_layout.addStretch()
        bar_layout.addWidget(self.stats_label)

        layout.addWidget(bar)

        self.screen = RemoteScreenWidget(self.session)
        layout.addWidget(self.screen, stretch=1)

        self.setCentralWidget(central)
        self.setStatusBar(QStatusBar())
        self.statusBar().showMessage("Ready. Click 'Scan LAN' or enter Host IP to connect.")

    def _apply_saved_settings(self) -> None:
        self.host_edit.setText(str(self._settings.get("host", "127.0.0.1")))
        self.port_spin.setValue(int(self._settings.get("port", DEFAULT_PORT)))
        self.pin_edit.setText(str(self._settings.get("pin", "")))
        recent: List[Dict[str, Any]] = self._settings.get("recent_hosts", [])
        if recent:
            self.lan_combo.blockSignals(True)
            self.lan_combo.clear()
            self.lan_combo.addItem("Recent / LAN Hosts...", None)
            for h in recent:
                ip = h.get("ip", "")
                port = h.get("port", DEFAULT_PORT)
                name = h.get("host_name") or ip
                self.lan_combo.addItem(f"{name} ({ip}:{port})", h)
            self.lan_combo.blockSignals(False)

    def _save_current_settings(self) -> None:
        if self._loading_settings:
            return
        self._settings["host"] = self.host_edit.text().strip()
        self._settings["port"] = int(self.port_spin.value())
        self._settings["pin"] = self.pin_edit.text()
        if not self.isFullScreen():
            self._settings["maximized"] = self.isMaximized()
            if not self.isMaximized():
                self._settings["window_width"] = self.width()
                self._settings["window_height"] = self.height()
        save_client_settings(self._settings, self._settings_path)

    def _record_recent_host(self, host_name: str, ip: str, port: int) -> None:
        recent: List[Dict[str, Any]] = [
            h
            for h in self._settings.get("recent_hosts", [])
            if not (h.get("ip") == ip and int(h.get("port", DEFAULT_PORT)) == port)
        ]
        recent.insert(0, {"host_name": host_name, "ip": ip, "port": port})
        self._settings["recent_hosts"] = recent[:10]
        self._save_current_settings()

    def _wire_signals(self) -> None:
        self.host_edit.textChanged.connect(lambda _: self._save_current_settings())
        self.port_spin.valueChanged.connect(lambda _: self._save_current_settings())
        self.pin_edit.textChanged.connect(lambda _: self._save_current_settings())
        self.session.connected.connect(self._on_connected)
        self.session.disconnected.connect(self._on_disconnected)
        self.session.frame_ready.connect(self._on_frame_ready)
        self.session.config_updated.connect(self._on_config_updated)
        self.session.latency_updated.connect(self._on_latency)

    def _apply_client_preferences(self) -> None:
        self.session.set_client_options(
            str(self._settings.get("decoder_backend", "auto")),
            float(self._settings.get("ping_interval_sec", 2)),
        )
        self.screen.set_render_options(
            str(self._settings.get("fit_mode", "keep_aspect")),
            bool(self._settings.get("smooth_scaling", True)),
            int(self._settings.get("mouse_rate_hz", 120)),
        )
        self.stats_label.setVisible(bool(self._settings.get("show_stats", True)))

    def _on_apply_client_settings(self, updated_client: Dict[str, Any]) -> None:
        self._settings.update(updated_client)
        self._apply_client_preferences()
        self._save_current_settings()
        self.statusBar().showMessage("Client preferences saved.")

    def _clear_recent_hosts(self) -> None:
        self._settings["recent_hosts"] = []
        self._save_current_settings()
        self.lan_combo.blockSignals(True)
        self.lan_combo.clear()
        self.lan_combo.addItem("Discovered LAN Hosts...", None)
        self.lan_combo.blockSignals(False)
        self.statusBar().showMessage("Recent hosts cleared.")

    def _scan_lan(self) -> None:
        disc_port = int(self._settings.get("discovery_port", DEFAULT_DISCOVERY_PORT))
        self.statusBar().showMessage(f"Scanning LAN (UDP {disc_port}) for MyIDD hosts...")
        QApplication.processEvents()
        hosts = discover_lan_hosts(discovery_port=disc_port)
        self.lan_combo.blockSignals(True)
        self.lan_combo.clear()
        if not hosts:
            self.lan_combo.addItem("No LAN hosts found", None)
            self.statusBar().showMessage("No LAN hosts found. You can still enter an IP manually.")
        else:
            self.lan_combo.addItem(f"Found {len(hosts)} host(s)...", None)
            for h in hosts:
                label = f"{h.get('host_name', 'Host')} ({h['ip']}:{h.get('port', DEFAULT_PORT)})"
                self.lan_combo.addItem(label, h)
            self.statusBar().showMessage(f"Found {len(hosts)} MyIDD host(s) on LAN.")
        self.lan_combo.blockSignals(False)

    def _on_lan_host_selected(self, idx: int) -> None:
        info = self.lan_combo.itemData(idx)
        if isinstance(info, dict):
            self.host_edit.setText(str(info.get("ip", "127.0.0.1")))
            self.port_spin.setValue(int(info.get("port", DEFAULT_PORT)))

    def _toggle_connect(self) -> None:
        self._reconnect_timer.stop()
        if self.session.is_connected:
            self._user_disconnected = True
            self.session.disconnect_from_host()
            return
        self._user_disconnected = False
        host = self.host_edit.text().strip()
        if not host:
            QMessageBox.warning(self, "Missing Host", "Please enter a host IP address.")
            return
        port = self.port_spin.value()
        pin = self.pin_edit.text()
        self.connect_btn.setEnabled(False)
        self.statusBar().showMessage(f"Connecting to {host}:{port}...")
        self.session.connect_to_host(host, port, pin)

    def _attempt_reconnect(self) -> None:
        if self.session.is_connected or self._user_disconnected:
            return
        host = self.host_edit.text().strip()
        if not host:
            return
        port = self.port_spin.value()
        pin = self.pin_edit.text()
        self.connect_btn.setEnabled(False)
        self.statusBar().showMessage(f"Auto-reconnecting to {host}:{port}...")
        self.session.connect_to_host(host, port, pin)

    def _on_connected(self, cfg: Dict[str, Any], status: Dict[str, Any]) -> None:
        self._reconnect_timer.stop()
        self.server_config = cfg
        self.server_status = status
        host_name = str(cfg.get("host_name") or self.host_edit.text().strip())
        self._record_recent_host(host_name, self.host_edit.text().strip(), self.port_spin.value())
        self.connect_btn.setEnabled(True)
        self.connect_btn.setText("Disconnect")
        self.connect_btn.setStyleSheet(
            "background: #da3633; color: white; font-weight: bold; padding: 4px 12px;"
        )
        self.cad_btn.setEnabled(True)
        self.screen.setFocus()
        if self.config_dialog is not None:
            self.config_dialog.set_connected(True)
            self.config_dialog.refresh_from_server(cfg, status)
        self.statusBar().showMessage(
            f"Connected to {cfg.get('host_name', self.host_edit.text())}."
        )

    def _on_disconnected(self, reason: str) -> None:
        self.connect_btn.setEnabled(True)
        self.connect_btn.setText("Connect")
        self.connect_btn.setStyleSheet(
            "background: #238636; color: white; font-weight: bold; padding: 4px 12px;"
        )
        self.cad_btn.setEnabled(False)
        self.screen.clear_frame()
        self.stats_label.setText("Idle")
        if self.config_dialog is not None:
            self.config_dialog.set_connected(False)
        if self._settings.get("auto_reconnect") and not self._user_disconnected:
            self.statusBar().showMessage(f"Disconnected ({reason}). Reconnecting in 3s...")
            self._reconnect_timer.start(3000)
        else:
            self.statusBar().showMessage(f"Disconnected: {reason}")

    def _on_frame_ready(self) -> None:
        item = self.session.take_latest_frame()
        if item is None:
            return
        image, width, height, frame_cnt, byte_len, codec_label, decode_ms = item
        self.screen.update_image(image)
        self._fps_count += frame_cnt
        self._fps_bytes += byte_len
        self._last_res = f"{width}x{height}"
        now = time.monotonic()
        dt = now - self._fps_last_ts
        if dt >= 1.0:
            fps = self._fps_count / dt
            kbps = (self._fps_bytes / 1024.0) / dt
            self.stats_label.setText(
                f"{self._last_res} | {codec_label} | {fps:.1f} FPS | net {self._last_rtt_ms:.1f}ms | dec {decode_ms:.1f}ms | {kbps:.0f} KB/s"
            )
            self._fps_count = 0
            self._fps_bytes = 0
            self._fps_last_ts = now

    def _on_latency(self, rtt_ms: float) -> None:
        self._last_rtt_ms = rtt_ms

    def _on_config_updated(
        self, cfg: Dict[str, Any], status: Dict[str, Any], err: str
    ) -> None:
        self.server_config = cfg
        self.server_status = status
        if self.config_dialog is not None:
            self.config_dialog.refresh_from_server(cfg, status, err or None)
        if err:
            self.statusBar().showMessage(f"Host config note: {err}")
        else:
            self.statusBar().showMessage("Host configuration updated.")

    def _open_config_dialog(self) -> None:
        connected = self.session.is_connected
        if self.config_dialog is None:
            self.config_dialog = HostConfigDialog(
                self.server_config,
                self.server_status,
                client_settings=self._settings,
                is_connected=connected,
                on_apply=self.session.update_config,
                on_apply_client=self._on_apply_client_settings,
                on_driver_action=self.session.send_driver_action,
                on_clear_recent=self._clear_recent_hosts,
                parent=self,
            )
        else:
            self.config_dialog.set_connected(connected)
            self.config_dialog.refresh_client_settings(self._settings)
        if connected:
            self.session.request_config()
        self.config_dialog.show()
        self.config_dialog.raise_()
        self.config_dialog.activateWindow()

    def closeEvent(self, event) -> None:  # noqa: N802
        self._save_current_settings()
        self.session.disconnect_from_host()
        super().closeEvent(event)


def main() -> None:
    app = QApplication(sys.argv)
    app.setStyle("Fusion")
    win = MainWindow()
    win.show()
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
