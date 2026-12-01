"""Unified Server, Virtual Display Driver, Video Encoding, and Client Preferences dialog."""

from __future__ import annotations

import copy
from typing import Any, Callable, Dict, Optional

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
    QGridLayout,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QSlider,
    QSpinBox,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)


class HostConfigDialog(QDialog):
    """Controls host display/IDD driver, video encoding, network/input, and local client settings."""

    def __init__(
        self,
        config: Dict[str, Any],
        status: Dict[str, Any],
        client_settings: Optional[Dict[str, Any]] = None,
        is_connected: bool = True,
        on_apply: Optional[Callable[[Dict[str, Any]], None]] = None,
        on_apply_client: Optional[Callable[[Dict[str, Any]], None]] = None,
        on_driver_action: Optional[Callable[[str, Dict[str, Any] | None], None]] = None,
        on_clear_recent: Optional[Callable[[], None]] = None,
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setWindowTitle("MyIDD Settings — Server, Driver & Client")
        self.setMinimumWidth(580)
        self._config = copy.deepcopy(config)
        self._status = copy.deepcopy(status)
        self._client_settings = copy.deepcopy(client_settings or {})
        self._is_connected = is_connected
        self._on_apply = on_apply
        self._on_apply_client = on_apply_client
        self._on_driver_action = on_driver_action
        self._on_clear_recent = on_clear_recent

        root = QVBoxLayout(self)

        # Status banner
        self.status_banner = QLabel()
        self.status_banner.setWordWrap(True)
        self.status_banner.setStyleSheet(
            "padding: 8px; border-radius: 6px; background: #1e2430; color: #c9d4e3;"
        )
        root.addWidget(self.status_banner)

        self.tabs = QTabWidget()
        self._display_tab = self._build_display_tab()
        self._stream_tab = self._build_stream_tab()
        self._host_tab = self._build_input_security_tab()
        self._client_tab = self._build_client_tab()

        self.tabs.addTab(self._display_tab, "Display & Driver")
        self.tabs.addTab(self._stream_tab, "Video & Encoding")
        self.tabs.addTab(self._host_tab, "Host, Network & Input")
        self.tabs.addTab(self._client_tab, "Client Preferences")
        root.addWidget(self.tabs)

        # Bottom buttons
        btn_row = QHBoxLayout()
        btn_row.addStretch()
        cancel_btn = QPushButton("Close")
        cancel_btn.clicked.connect(self.close)
        self.apply_btn = QPushButton("Apply & Save")
        self.apply_btn.setStyleSheet(
            "background: #2f6fed; color: white; font-weight: bold; padding: 6px 16px;"
        )
        self.apply_btn.clicked.connect(self._handle_apply)
        btn_row.addWidget(cancel_btn)
        btn_row.addWidget(self.apply_btn)
        root.addLayout(btn_row)

        self.refresh_client_settings(self._client_settings)
        self.set_connected(self._is_connected)
        if self._is_connected and self._config:
            self.refresh_from_server(self._config, self._status)
        else:
            self.tabs.setCurrentWidget(self._client_tab)

    def _build_display_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)

        # Dedicated Full IDD Control mode box
        full_idd_box = QGroupBox("Full Remote Control via IDD Driver")
        full_idd_layout = QVBoxLayout(full_idd_box)
        self.full_idd_check = QCheckBox(
            "Enable Full Control via MyIDD Virtual Display Driver"
        )
        self.full_idd_check.setStyleSheet("font-weight: bold;")
        self.full_idd_check.toggled.connect(self._sync_full_idd_ui)
        full_idd_hint = QLabel(
            "Keeps the MyIDD virtual display always plugged, sets it as the exclusive screen "
            "(detaches physical monitors), routes all capture & mouse/keyboard input through it, "
            "and persists across reboots (including Windows login screen)."
        )
        full_idd_hint.setWordWrap(True)
        full_idd_hint.setStyleSheet("color: #8b949e; font-size: 11px;")
        full_idd_layout.addWidget(self.full_idd_check)
        full_idd_layout.addWidget(full_idd_hint)
        layout.addWidget(full_idd_box)

        form = QFormLayout()

        self.idd_mode_combo = QComboBox()
        self.idd_mode_combo.addItem("Auto when headless (Default)", "auto_when_headless")
        self.idd_mode_combo.addItem("Always On", "always_on")
        self.idd_mode_combo.addItem("Plug on Client Connect", "on_connect")
        self.idd_mode_combo.addItem("Disabled", "disabled")
        form.addRow("Virtual Display Mode:", self.idd_mode_combo)

        self.target_monitor_combo = QComboBox()
        form.addRow("Capture Target Monitor:", self.target_monitor_combo)

        self.role_combo = QComboBox()
        self.role_combo.addItem("Secondary / Sub Screen (Default)", "secondary")
        self.role_combo.addItem("Primary Screen", "primary")
        self.role_combo.addItem("Virtual Only (Detach Physical)", "only")
        self.role_combo.addItem("Mirror / Clone", "mirror")
        self.role_combo.currentIndexChanged.connect(self._sync_position_enabled)
        form.addRow("Multi-Screen Role:", self.role_combo)

        self.pos_combo = QComboBox()
        self.pos_combo.addItem("Right of Primary (Default)", "right")
        self.pos_combo.addItem("Left of Primary", "left")
        self.pos_combo.addItem("Above Primary", "top")
        self.pos_combo.addItem("Below Primary", "bottom")
        form.addRow("Sub-Screen Position:", self.pos_combo)

        self.res_combo = QComboBox()
        self.res_combo.setEditable(True)
        self.res_combo.setInsertPolicy(QComboBox.InsertPolicy.NoInsert)
        for label, val in [
            ("native", "native"),
            ("1280x720", "1280x720"),
            ("1600x900", "1600x900"),
            ("1920x1080", "1920x1080"),
            ("2560x1440", "2560x1440"),
            ("3440x1440", "3440x1440"),
            ("3840x2160", "3840x2160"),
        ]:
            self.res_combo.addItem(label, val)
        self.res_combo.setToolTip("Select a preset or type a custom WxH resolution (e.g. 1920x1200)")
        form.addRow("Resolution (WxH or native):", self.res_combo)

        self.hz_combo = QComboBox()
        for hz in (30, 60, 90, 120, 144):
            self.hz_combo.addItem(f"{hz} Hz", hz)
        form.addRow("Refresh Rate:", self.hz_combo)

        layout.addLayout(form)

        # Quick driver & display actions
        actions_box = QGroupBox("Virtual Display Driver & Monitor Actions")
        actions_grid = QGridLayout(actions_box)
        actions = [
            ("Plug Virtual", "plug_virtual"),
            ("Unplug Virtual", "unplug_virtual"),
            ("Set Virtual Mode", "set_virtual_mode"),
            ("Apply Topology", "apply_topology"),
            ("Recover Physical", "recover_physical"),
            ("Refresh List", "refresh_displays"),
        ]
        for idx, (text, action) in enumerate(actions):
            btn = QPushButton(text)
            btn.clicked.connect(
                lambda _=False, a=action, t=text: self._trigger_driver_action(a, t)
            )
            actions_grid.addWidget(btn, idx // 3, idx % 3)
        layout.addWidget(actions_box)
        layout.addStretch()
        return page

    def _build_stream_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)
        form = QFormLayout()

        self.codec_combo = QComboBox()
        self.codec_combo.addItem("H.264 / AVC (Hardware GPU, Recommended)", "h264")
        self.codec_combo.addItem("H.265 / HEVC (Hardware GPU, Lowest Bandwidth)", "h265")
        self.codec_combo.addItem("JPEG (Legacy / High Bandwidth)", "jpeg")
        self.codec_combo.currentIndexChanged.connect(self._sync_codec_ui)
        form.addRow("Video Codec:", self.codec_combo)

        self.encoder_pref_combo = QComboBox()
        self.encoder_pref_combo.addItem("Auto (Hardware GPU → Software)", "auto")
        self.encoder_pref_combo.addItem("Hardware GPU Only (NVENC / QSV / AMF)", "hardware_only")
        self.encoder_pref_combo.addItem("Software CPU Only", "software")
        form.addRow("Server Encoder Backend:", self.encoder_pref_combo)

        self.bitrate_spin = QSpinBox()
        self.bitrate_spin.setRange(500, 50000)
        self.bitrate_spin.setSingleStep(500)
        self.bitrate_spin.setSuffix(" kbps")
        self.bitrate_spin.setValue(4000)
        form.addRow("Video Bitrate (H.264/H.265):", self.bitrate_spin)

        self.keyframe_spin = QSpinBox()
        self.keyframe_spin.setRange(1, 10)
        self.keyframe_spin.setSuffix(" s")
        self.keyframe_spin.setValue(2)
        form.addRow("Keyframe (IDR) Interval:", self.keyframe_spin)

        self.fps_spin = QSpinBox()
        self.fps_spin.setRange(5, 120)
        self.fps_spin.setSuffix(" FPS")
        form.addRow("Target Frame Rate:", self.fps_spin)

        q_row = QHBoxLayout()
        self.quality_slider = QSlider(Qt.Orientation.Horizontal)
        self.quality_slider.setRange(25, 98)
        self.quality_label = QLabel("75")
        self.quality_label.setFixedWidth(32)
        self.quality_slider.valueChanged.connect(
            lambda v: self.quality_label.setText(str(v))
        )
        q_row.addWidget(self.quality_slider)
        q_row.addWidget(self.quality_label)
        form.addRow("JPEG Quality:", q_row)

        self.scale_combo = QComboBox()
        self.scale_combo.addItem("100% (Native)", 1.0)
        self.scale_combo.addItem("75% (Balanced)", 0.75)
        self.scale_combo.addItem("50% (Low Bandwidth)", 0.5)
        self.scale_combo.addItem("25% (Ultra Low Bandwidth)", 0.25)
        form.addRow("Stream Scale:", self.scale_combo)

        self.cursor_check = QCheckBox("Render remote Windows mouse cursor")
        form.addRow("Cursor:", self.cursor_check)

        layout.addLayout(form)

        stream_actions = QHBoxLayout()
        kf_btn = QPushButton("Force Keyframe (IDR)")
        kf_btn.clicked.connect(
            lambda: self._trigger_driver_action("force_keyframe", "Force Keyframe")
        )
        stream_actions.addWidget(kf_btn)
        stream_actions.addStretch()
        layout.addLayout(stream_actions)
        layout.addStretch()
        return page

    def _build_input_security_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)
        form = QFormLayout()

        self.allow_mouse_check = QCheckBox("Allow remote mouse input")
        form.addRow("Mouse:", self.allow_mouse_check)

        self.allow_key_check = QCheckBox("Allow remote keyboard input")
        form.addRow("Keyboard:", self.allow_key_check)

        self.host_name_edit = QLineEdit()
        form.addRow("LAN Host Name:", self.host_name_edit)

        self.listen_port_spin = QSpinBox()
        self.listen_port_spin.setRange(1, 65535)
        self.listen_port_spin.setValue(19800)
        form.addRow("Server TCP Port:", self.listen_port_spin)

        self.discovery_port_spin = QSpinBox()
        self.discovery_port_spin.setRange(1, 65535)
        self.discovery_port_spin.setValue(19801)
        form.addRow("Server UDP Discovery Port:", self.discovery_port_spin)

        pin_row = QHBoxLayout()
        self.pin_edit = QLineEdit()
        self.pin_edit.setEchoMode(QLineEdit.EchoMode.Password)
        self.pin_edit.setPlaceholderText("Leave blank for no PIN")
        self.show_pin_check = QCheckBox("Show")
        self.show_pin_check.toggled.connect(
            lambda checked: self.pin_edit.setEchoMode(
                QLineEdit.EchoMode.Normal if checked else QLineEdit.EchoMode.Password
            )
        )
        pin_row.addWidget(self.pin_edit)
        pin_row.addWidget(self.show_pin_check)
        form.addRow("Access PIN:", pin_row)

        self.auto_start_check = QCheckBox("Auto-start Windows Service on boot")
        form.addRow("Service:", self.auto_start_check)

        layout.addLayout(form)
        port_note = QLabel("Note: TCP/UDP port changes take effect after restarting the host server.")
        port_note.setStyleSheet("color: #8b949e; font-size: 11px;")
        layout.addWidget(port_note)
        layout.addStretch()
        return page

    def _build_client_tab(self) -> QWidget:
        page = QWidget()
        layout = QVBoxLayout(page)
        form = QFormLayout()

        self.decoder_combo = QComboBox()
        self.decoder_combo.addItem("Auto (CUDA → D3D11VA → CPU)", "auto")
        self.decoder_combo.addItem("NVIDIA CUDA / NVDEC (Hardware)", "cuda")
        self.decoder_combo.addItem("Windows D3D11VA (Hardware)", "d3d11va")
        self.decoder_combo.addItem("Software CPU", "cpu")
        form.addRow("Video Decoder Backend:", self.decoder_combo)

        self.fit_mode_combo = QComboBox()
        self.fit_mode_combo.addItem("Fit Window (Keep Aspect Ratio)", "keep_aspect")
        self.fit_mode_combo.addItem("Stretch to Fill Window", "stretch")
        self.fit_mode_combo.addItem("1:1 Native Pixels (Centered)", "native_1to1")
        form.addRow("Display Fit Mode:", self.fit_mode_combo)

        self.smooth_scaling_check = QCheckBox("Smooth bilinear scaling (uncheck for sharpest/fastest)")
        form.addRow("Scaling Filter:", self.smooth_scaling_check)

        self.mouse_rate_spin = QSpinBox()
        self.mouse_rate_spin.setRange(30, 240)
        self.mouse_rate_spin.setSingleStep(10)
        self.mouse_rate_spin.setSuffix(" Hz")
        form.addRow("Mouse Move Send Rate:", self.mouse_rate_spin)

        self.ping_interval_spin = QSpinBox()
        self.ping_interval_spin.setRange(1, 10)
        self.ping_interval_spin.setSuffix(" s")
        form.addRow("Latency Ping Interval:", self.ping_interval_spin)

        self.client_disc_port_spin = QSpinBox()
        self.client_disc_port_spin.setRange(1, 65535)
        self.client_disc_port_spin.setValue(19801)
        form.addRow("LAN Scan UDP Port:", self.client_disc_port_spin)

        self.auto_reconnect_check = QCheckBox("Auto-reconnect after unexpected disconnect (3s)")
        form.addRow("Reconnect:", self.auto_reconnect_check)

        self.show_stats_check = QCheckBox("Show FPS, codec, latency & bandwidth in toolbar")
        form.addRow("Toolbar Stats:", self.show_stats_check)

        layout.addLayout(form)

        btn_row = QHBoxLayout()
        clear_btn = QPushButton("Clear Recent Hosts")
        clear_btn.clicked.connect(self._handle_clear_recent)
        btn_row.addWidget(clear_btn)
        btn_row.addStretch()
        layout.addLayout(btn_row)
        layout.addStretch()
        return page

    def _handle_clear_recent(self) -> None:
        if self._on_clear_recent is not None:
            self._on_clear_recent()

    def set_connected(self, connected: bool) -> None:
        self._is_connected = connected
        for tab in (self._display_tab, self._stream_tab, self._host_tab):
            tab.setEnabled(connected)
        if connected:
            self.apply_btn.setText("Apply & Save All")
        else:
            self.apply_btn.setText("Save Client Settings")
            self.status_banner.setText(
                "<b>Status:</b> Not connected to a host server.<br>"
                "<span style='color:#8b949e;'>Client Preferences can be edited anytime; "
                "connect to a host to adjust Server &amp; Virtual Display Driver settings.</span>"
            )

    def _current_resolution_text(self) -> str:
        text = self.res_combo.currentText().strip()
        if not text:
            return "1920x1080"
        return text

    def _trigger_driver_action(self, action: str, label: str) -> None:
        if not self._is_connected or self._on_driver_action is None:
            return
        self.status_banner.setText(
            f"{self.status_banner.text().split('<br>')[0]}"
            f"<br><span style='color:#58a6ff;'>Running: {label}...</span>"
        )
        extra = {
            "resolution": self._current_resolution_text(),
            "refresh_rate": int(self.hz_combo.currentData()),
        }
        self._on_driver_action(action, extra)

    def _sync_full_idd_ui(self) -> None:
        full_idd = self.full_idd_check.isChecked()
        if full_idd:
            self._select_combo_data(self.idd_mode_combo, "always_on")
            self._select_combo_data(self.target_monitor_combo, "virtual")
            self._select_combo_data(self.role_combo, "only")
            if hasattr(self, "allow_mouse_check"):
                self.allow_mouse_check.setChecked(True)
            if hasattr(self, "allow_key_check"):
                self.allow_key_check.setChecked(True)
        self.idd_mode_combo.setEnabled(not full_idd)
        self.target_monitor_combo.setEnabled(not full_idd)
        self.role_combo.setEnabled(not full_idd)
        self._sync_position_enabled()

    def _sync_codec_ui(self) -> None:
        is_jpeg = self.codec_combo.currentData() == "jpeg"
        self.encoder_pref_combo.setEnabled(not is_jpeg)
        self.bitrate_spin.setEnabled(not is_jpeg)
        self.keyframe_spin.setEnabled(not is_jpeg)
        self.quality_slider.setEnabled(is_jpeg)

    def _sync_position_enabled(self) -> None:
        is_sec = (not self.full_idd_check.isChecked()) and (
            self.role_combo.currentData() == "secondary"
        )
        self.pos_combo.setEnabled(is_sec)

    def _select_combo_data(self, combo: QComboBox, value: Any) -> None:
        for idx in range(combo.count()):
            if combo.itemData(idx) == value:
                combo.setCurrentIndex(idx)
                return

    def refresh_client_settings(self, settings: Dict[str, Any]) -> None:
        self._client_settings = copy.deepcopy(settings)
        self._select_combo_data(self.decoder_combo, str(settings.get("decoder_backend", "auto")).lower())
        self._select_combo_data(self.fit_mode_combo, str(settings.get("fit_mode", "keep_aspect")))
        self.smooth_scaling_check.setChecked(bool(settings.get("smooth_scaling", True)))
        self.mouse_rate_spin.setValue(int(settings.get("mouse_rate_hz", 120)))
        self.ping_interval_spin.setValue(int(settings.get("ping_interval_sec", 2)))
        self.client_disc_port_spin.setValue(int(settings.get("discovery_port", 19801)))
        self.auto_reconnect_check.setChecked(bool(settings.get("auto_reconnect", False)))
        self.show_stats_check.setChecked(bool(settings.get("show_stats", True)))

    def refresh_from_server(
        self, config: Dict[str, Any], status: Dict[str, Any], message: str | None = None
    ) -> None:
        self._config = copy.deepcopy(config)
        self._status = copy.deepcopy(status)

        idd = status.get("idd", {})
        if idd.get("driver_connected"):
            state_lbl = "Plugged" if idd.get("plugged") else "Unplugged"
            sf_lbl = " | Direct SwapChain Capture" if idd.get("shared_frame_ready") else ""
            idd_text = f"IDD Driver: Connected ({state_lbl}{sf_lbl})"
        else:
            idd_text = "IDD Driver: Not installed / Not running (using active Windows displays)"
        mode_text = "Windows Service" if status.get("running_as_service") else "Console Mode"
        enc_text = status.get("active_encoder") or "Auto"
        banner = (
            f"<b>Host Mode:</b> {mode_text} &nbsp;|&nbsp; <b>{idd_text}</b>"
            f"<br><b>Encoder:</b> {enc_text}"
        )
        if message:
            banner += f"<br><span style='color:#f5b942;'>Note: {message}</span>"
        self.status_banner.setText(banner)

        disp = config.get("display", {})
        self.full_idd_check.blockSignals(True)
        self.full_idd_check.setChecked(bool(disp.get("full_idd_control", False)))
        self.full_idd_check.blockSignals(False)
        self._select_combo_data(self.idd_mode_combo, disp.get("virtual_display_mode", "auto_when_headless"))
        self._select_combo_data(self.role_combo, disp.get("monitor_role", "secondary"))
        self._select_combo_data(self.pos_combo, disp.get("monitor_position", "right"))

        res_val = str(disp.get("resolution", "1920x1080"))
        idx = self.res_combo.findData(res_val)
        if idx >= 0:
            self.res_combo.setCurrentIndex(idx)
        else:
            self.res_combo.setEditText(res_val)

        self._select_combo_data(self.hz_combo, int(disp.get("refresh_rate", 60)))

        # Populate live monitor list
        self.target_monitor_combo.clear()
        self.target_monitor_combo.addItem("Auto (Prefer Virtual IDD, else Primary)", "auto")
        self.target_monitor_combo.addItem("Virtual Display Only", "virtual")
        for m in status.get("monitors", []):
            tags = []
            if m.get("is_virtual"):
                tags.append("Virtual IDD")
            if m.get("is_primary"):
                tags.append("Primary")
            tag_str = f" [{', '.join(tags)}]" if tags else ""
            label = (
                f"{m['device_name']} - {m['width']}x{m['height']}@{m['refresh_hz']}Hz"
                f" ({m['x']},{m['y']}){tag_str}"
            )
            self.target_monitor_combo.addItem(label, m["device_name"])
        self._select_combo_data(self.target_monitor_combo, disp.get("target_monitor", "auto"))
        self._sync_full_idd_ui()

        stream = config.get("stream", {})
        self._select_combo_data(self.codec_combo, str(stream.get("codec", "h264")).lower())
        self._select_combo_data(
            self.encoder_pref_combo, str(stream.get("encoder_preference", "auto")).lower()
        )
        self.bitrate_spin.setValue(int(stream.get("bitrate_kbps", 4000)))
        self.keyframe_spin.setValue(int(stream.get("keyframe_interval_sec", 2)))
        self.fps_spin.setValue(int(stream.get("fps", 30)))
        self.quality_slider.setValue(int(stream.get("quality", 75)))
        self._select_combo_data(self.scale_combo, float(stream.get("scale", 1.0)))
        self.cursor_check.setChecked(bool(stream.get("capture_cursor", True)))
        self._sync_codec_ui()

        inp = config.get("input", {})
        self.allow_mouse_check.setChecked(bool(inp.get("allow_mouse", True)))
        self.allow_key_check.setChecked(bool(inp.get("allow_keyboard", True)))

        self.host_name_edit.setText(str(config.get("host_name", "")))
        self.listen_port_spin.setValue(int(config.get("listen_port", 19800)))
        self.discovery_port_spin.setValue(int(config.get("discovery_port", 19801)))
        self.pin_edit.setText(str(config.get("pin", "")))

        svc = config.get("service", {})
        self.auto_start_check.setChecked(bool(svc.get("auto_start_on_boot", True)))

    def _handle_apply(self) -> None:
        # 1. Always save local client preferences
        if self._on_apply_client is not None:
            client_updated = {
                "decoder_backend": self.decoder_combo.currentData(),
                "fit_mode": self.fit_mode_combo.currentData(),
                "smooth_scaling": self.smooth_scaling_check.isChecked(),
                "mouse_rate_hz": int(self.mouse_rate_spin.value()),
                "ping_interval_sec": int(self.ping_interval_spin.value()),
                "discovery_port": int(self.client_disc_port_spin.value()),
                "auto_reconnect": self.auto_reconnect_check.isChecked(),
                "show_stats": self.show_stats_check.isChecked(),
            }
            self._on_apply_client(client_updated)

        # 2. If connected, push updated server/driver config to host
        if not self._is_connected or self._on_apply is None:
            return

        updated = copy.deepcopy(self._config)
        updated["host_name"] = self.host_name_edit.text().strip() or updated.get("host_name", "MyIDD-Host")
        updated["listen_port"] = int(self.listen_port_spin.value())
        updated["discovery_port"] = int(self.discovery_port_spin.value())
        updated["pin"] = self.pin_edit.text()

        updated.setdefault("display", {}).update(
            {
                "full_idd_control": self.full_idd_check.isChecked(),
                "virtual_display_mode": self.idd_mode_combo.currentData(),
                "target_monitor": self.target_monitor_combo.currentData(),
                "monitor_role": self.role_combo.currentData(),
                "monitor_position": self.pos_combo.currentData(),
                "resolution": self._current_resolution_text(),
                "refresh_rate": int(self.hz_combo.currentData()),
            }
        )
        updated.setdefault("stream", {}).update(
            {
                "codec": self.codec_combo.currentData(),
                "encoder_preference": self.encoder_pref_combo.currentData(),
                "bitrate_kbps": int(self.bitrate_spin.value()),
                "keyframe_interval_sec": int(self.keyframe_spin.value()),
                "fps": int(self.fps_spin.value()),
                "quality": int(self.quality_slider.value()),
                "scale": float(self.scale_combo.currentData()),
                "capture_cursor": self.cursor_check.isChecked(),
            }
        )
        updated.setdefault("input", {}).update(
            {
                "allow_mouse": self.allow_mouse_check.isChecked(),
                "allow_keyboard": self.allow_key_check.isChecked(),
            }
        )
        updated.setdefault("service", {}).update(
            {
                "auto_start_on_boot": self.auto_start_check.isChecked(),
            }
        )
        self._on_apply(updated)
