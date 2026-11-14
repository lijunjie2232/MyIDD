"""Parsec-inspired Host Server configuration dialog."""

from __future__ import annotations

import copy
from typing import Any, Callable, Dict

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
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
    """Controls host display/IDD topology, streaming quality, and input/security settings."""

    def __init__(
        self,
        config: Dict[str, Any],
        status: Dict[str, Any],
        on_apply: Callable[[Dict[str, Any]], None],
        on_driver_action: Callable[[str, Dict[str, Any] | None], None],
        parent: QWidget | None = None,
    ) -> None:
        super().__init__(parent)
        self.setWindowTitle("Host Server Configuration")
        self.setMinimumWidth(520)
        self._config = copy.deepcopy(config)
        self._status = copy.deepcopy(status)
        self._on_apply = on_apply
        self._on_driver_action = on_driver_action

        root = QVBoxLayout(self)

        # Status banner
        self.status_banner = QLabel()
        self.status_banner.setWordWrap(True)
        self.status_banner.setStyleSheet(
            "padding: 8px; border-radius: 6px; background: #1e2430; color: #c9d4e3;"
        )
        root.addWidget(self.status_banner)

        tabs = QTabWidget()
        tabs.addTab(self._build_display_tab(), "Display & Virtual IDD")
        tabs.addTab(self._build_stream_tab(), "Stream Quality")
        tabs.addTab(self._build_input_security_tab(), "Input & Host")
        root.addWidget(tabs)

        # Bottom buttons
        btn_row = QHBoxLayout()
        btn_row.addStretch()
        cancel_btn = QPushButton("Close")
        cancel_btn.clicked.connect(self.close)
        apply_btn = QPushButton("Apply & Save on Host")
        apply_btn.setStyleSheet(
            "background: #2f6fed; color: white; font-weight: bold; padding: 6px 14px;"
        )
        apply_btn.clicked.connect(self._handle_apply)
        btn_row.addWidget(cancel_btn)
        btn_row.addWidget(apply_btn)
        root.addLayout(btn_row)

        self.refresh_from_server(self._config, self._status)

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
        for label, val in [
            ("Keep Native", "native"),
            ("1280 x 720 (720p)", "1280x720"),
            ("1600 x 900", "1600x900"),
            ("1920 x 1080 (1080p)", "1920x1080"),
            ("2560 x 1440 (1440p)", "2560x1440"),
            ("3840 x 2160 (4K)", "3840x2160"),
        ]:
            self.res_combo.addItem(label, val)
        form.addRow("Resolution:", self.res_combo)

        self.hz_combo = QComboBox()
        for hz in (30, 60, 120):
            self.hz_combo.addItem(f"{hz} Hz", hz)
        form.addRow("Refresh Rate:", self.hz_combo)

        layout.addLayout(form)

        # Quick driver actions
        actions_box = QGroupBox("Virtual Display Driver Actions")
        actions_row = QHBoxLayout(actions_box)
        for text, action in [
            ("Plug Virtual", "plug_virtual"),
            ("Unplug Virtual", "unplug_virtual"),
            ("Apply Topology", "apply_topology"),
            ("Refresh List", "refresh_displays"),
        ]:
            btn = QPushButton(text)
            btn.clicked.connect(
                lambda _=False, a=action, t=text: self._trigger_driver_action(a, t)
            )
            actions_row.addWidget(btn)
        layout.addWidget(actions_box)
        layout.addStretch()
        return page

    def _build_stream_tab(self) -> QWidget:
        page = QWidget()
        form = QFormLayout(page)

        self.fps_spin = QSpinBox()
        self.fps_spin.setRange(5, 60)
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
        form.addRow("Stream Scale:", self.scale_combo)

        self.cursor_check = QCheckBox("Render remote Windows mouse cursor")
        form.addRow("Cursor:", self.cursor_check)

        return page

    def _build_input_security_tab(self) -> QWidget:
        page = QWidget()
        form = QFormLayout(page)

        self.allow_mouse_check = QCheckBox("Allow remote mouse input")
        form.addRow("Mouse:", self.allow_mouse_check)

        self.allow_key_check = QCheckBox("Allow remote keyboard input")
        form.addRow("Keyboard:", self.allow_key_check)

        self.host_name_edit = QLineEdit()
        form.addRow("LAN Host Name:", self.host_name_edit)

        self.pin_edit = QLineEdit()
        self.pin_edit.setEchoMode(QLineEdit.EchoMode.Password)
        self.pin_edit.setPlaceholderText("Leave blank for no PIN")
        form.addRow("Access PIN:", self.pin_edit)

        return page

    def _trigger_driver_action(self, action: str, label: str) -> None:
        self.status_banner.setText(
            f"{self.status_banner.text().split('<br>')[0]}"
            f"<br><span style='color:#58a6ff;'>Running: {label}...</span>"
        )
        extra = {
            "resolution": self.res_combo.currentData(),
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

    def refresh_from_server(
        self, config: Dict[str, Any], status: Dict[str, Any], message: str | None = None
    ) -> None:
        self._config = copy.deepcopy(config)
        self._status = copy.deepcopy(status)

        idd = status.get("idd", {})
        idd_text = (
            f"IDD Driver: Connected ({'Plugged' if idd.get('plugged') else 'Unplugged'})"
            if idd.get("driver_connected")
            else "IDD Driver: Not installed / Not running (using active Windows displays)"
        )
        mode_text = "Windows Service" if status.get("running_as_service") else "Console Mode"
        banner = f"<b>Host Mode:</b> {mode_text} &nbsp;|&nbsp; <b>{idd_text}</b>"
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
        self._select_combo_data(self.res_combo, disp.get("resolution", "1920x1080"))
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
        self.fps_spin.setValue(int(stream.get("fps", 30)))
        self.quality_slider.setValue(int(stream.get("quality", 75)))
        self._select_combo_data(self.scale_combo, float(stream.get("scale", 1.0)))
        self.cursor_check.setChecked(bool(stream.get("capture_cursor", True)))

        inp = config.get("input", {})
        self.allow_mouse_check.setChecked(bool(inp.get("allow_mouse", True)))
        self.allow_key_check.setChecked(bool(inp.get("allow_keyboard", True)))

        self.host_name_edit.setText(str(config.get("host_name", "")))
        self.pin_edit.setText(str(config.get("pin", "")))

    def _handle_apply(self) -> None:
        updated = copy.deepcopy(self._config)
        updated["host_name"] = self.host_name_edit.text().strip() or updated.get("host_name", "MyIDD-Host")
        updated["pin"] = self.pin_edit.text()

        updated.setdefault("display", {}).update(
            {
                "full_idd_control": self.full_idd_check.isChecked(),
                "virtual_display_mode": self.idd_mode_combo.currentData(),
                "target_monitor": self.target_monitor_combo.currentData(),
                "monitor_role": self.role_combo.currentData(),
                "monitor_position": self.pos_combo.currentData(),
                "resolution": self.res_combo.currentData(),
                "refresh_rate": int(self.hz_combo.currentData()),
            }
        )
        updated.setdefault("stream", {}).update(
            {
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
        self._on_apply(updated)
