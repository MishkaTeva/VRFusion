#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
VRFusion Control Center
Единая панель управления VR-системой (Samsung S21 FE + SteamVR + Kinect 360)
"""

import sys
import ipaddress
import json
import math
import os
import queue
import shutil
import time
import socket
import subprocess
import threading
import tkinter as tk
from tkinter import ttk, messagebox

VR_DIR = os.path.dirname(os.path.abspath(__file__))
ADB_PATH = os.path.join(VR_DIR, "platform-tools", "adb.exe")
PHONE_CMD_PORT = 9552
DRIVER_CMD_PORT = 9555
CREATE_NO_WINDOW = 0x08000000
STOP_WAIT_SECONDS = 60  # Launcher budget (52 s) plus wrapper/exit margin.
DEFAULT_ADB_TARGET = "192.168.31.6:5555"
LEGACY_MIC_UNAVAILABLE = "Микрофон недоступен в резервной панели. Используйте управление звуком в основном VRFusion Control Center (vrfusion_ui.exe)."


def _configured_adb_target():
    serial = os.environ.get("VRFUSION_ADB_SERIAL", "").strip()
    if serial:
        return serial
    address = os.environ.get("VRFUSION_PHONE_IP", "").strip()
    if address:
        return f"{address}:5555" if _wifi_adb_endpoint(f"{address}:5555") else ""
    try:
        with open(os.path.join(VR_DIR, "vrfusion_ui_cfg.json"), encoding="utf-8") as file:
            target = json.load(file).get("adb_target")
            if isinstance(target, str):
                return target.strip()
    except (OSError, ValueError, AttributeError):
        pass
    return DEFAULT_ADB_TARGET


def _wifi_adb_endpoint(target):
    host, sep, port = target.partition(":")
    if not sep or not 1 <= len(port) <= 5 or not port.isascii() or not port.isdigit() or not 1 <= int(port) <= 65535:
        return None
    try:
        address = ipaddress.IPv4Address(host)
    except ValueError:
        return None
    if address.is_loopback or address.is_multicast or address.is_unspecified or host == "192.168.31.124":
        return None
    return host


def _stop_outcome(code, stdout):
    markers = [line.strip() for line in stdout.splitlines() if line.startswith("VRFUSION_STOP status=")]
    if len(markers) != 1:
        return "failed"
    status = markers[0].removeprefix("VRFUSION_STOP status=")
    if code == 0 and status in ("stopped", "idle"):
        return status
    if code == 2 and status == "timeout":
        return status
    return "failed"

def _flag(value):
    return value == "1"


def _adb_serial_for_phone(output, phone_ip, requested_serial):
    devices = []
    for line in output.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1] == "device":
            serial = parts[0]
            if not serial.startswith("emulator-") and serial.split(":", 1)[0] != "192.168.31.124":
                devices.append(serial)
    if requested_serial:
        return requested_serial if requested_serial in devices else None
    matching = [serial for serial in devices if ":" in serial and serial.split(":", 1)[0] == phone_ip]
    if len(matching) == 1:
        return matching[0]
    return devices[0] if len(devices) == 1 and ":" not in devices[0] else None


class VRFusionControlCenter:
    def __init__(self, root):
        self.root = root
        self.root.title("VRFusion Unified Control Center")
        self.root.geometry("900x870")
        self.root.minsize(860, 800)
        self.root.configure(bg="#121318")

        # Connection & State
        self.serial = None
        self.adb_target = _configured_adb_target()
        self.adb_wifi_host = _wifi_adb_endpoint(self.adb_target)
        self.phone_ip = self.adb_wifi_host or ""
        self.adb_waiting_for_auth = False
        self.start_process = None
        self._start_stop_requested = False
        self.stop_result = None
        self.connection_type = "NONE"
        self.imu_alive = False
        self.radar_sample = None
        self.is_connected = False
        self.driver_connected = False
        self.polling_active = os.environ.get("VRFUSION_UI_OFFLINE_PREVIEW") != "1"

        # Headset & Tracking State
        self.orientation_sample = None
        self.batt = None
        self.batt_charging = False
        self._last_batt_poll = 0.0
        self.roll_inv = False
        self.flip_180 = False
        self.kinect_mirror = False
        self.kinect_tilt = 0
        self.kinect_seated = False
        self.kinect_height = 0.0
        self.kinect_tracking = False
        self.kinect_auto_tilt = True
        self.kinect_motor_locked = False
        self.kinect_ax = 0.0
        self.kinect_ay = -1.0
        self.kinect_az = 0.0
        self.kinect_pitch = 0.0
        self.kinect_roll = 0.0
        self.cam_mode = 0
        self.cam_preview_proc = None

        # Debounce timers
        self._scale_job = None
        self._offset_job = None
        self._ipd_job = None
        self._ui_scale_job = None
        self._divider_job = None
        self._tilt_job = None
        self._tilt_dragging = False

        self._init_styles()
        self._build_ui()

        # Background telemetry poller
        if self.polling_active:
            self.telemetry_thread = threading.Thread(target=self._telemetry_worker, daemon=True)
            self.telemetry_thread.start()
        else:
            self._disable_preview_controls(self.root)

    def _disable_preview_controls(self, widget):
        if isinstance(widget, (tk.Button, tk.Scale, tk.Checkbutton, ttk.Button, ttk.Scale, ttk.Checkbutton)):
            widget.configure(state=tk.DISABLED)
        for child in widget.winfo_children():
            self._disable_preview_controls(child)

    def _init_styles(self):
        style = ttk.Style()
        style.theme_use("clam")

        bg_card = "#1a1d26"
        fg_text = "#e2e8f0"
        fg_muted = "#94a3b8"
        accent_blue = "#00d2ff"
        accent_green = "#00e676"

        style.configure(".", background="#121318", foreground=fg_text)
        style.configure("Card.TFrame", background=bg_card, relief="flat")
        style.configure("Header.TLabel", font=("Segoe UI", 16, "bold"), foreground="#ffffff", background="#121318")
        style.configure("SubHeader.TLabel", font=("Segoe UI", 9), foreground=fg_muted, background="#121318")
        style.configure("Section.TLabel", font=("Segoe UI", 11, "bold"), foreground=accent_blue, background=bg_card)
        style.configure("Label.TLabel", font=("Segoe UI", 9), foreground=fg_text, background=bg_card)
        style.configure("Value.TLabel", font=("Segoe UI", 9, "bold"), foreground=accent_green, background=bg_card)

        style.configure("Horizontal.TScale",
                        background=bg_card,
                        troughcolor="#2d3345",
                        sliderrelief="flat")

    def _build_ui(self):
        # 1. Header
        header_frame = tk.Frame(self.root, bg="#121318", pady=10)
        header_frame.pack(fill=tk.X, padx=16)

        title_box = tk.Frame(header_frame, bg="#121318")
        title_box.pack(side=tk.LEFT)

        ttk.Label(title_box, text="⚡ VRFUSION CONTROL CENTER", style="Header.TLabel").pack(anchor="w")
        ttk.Label(title_box, text="Запасная панель • SteamVR • Kinect 360 FBT", style="SubHeader.TLabel").pack(anchor="w")

        status_box = tk.Frame(header_frame, bg="#121318")
        status_box.pack(side=tk.RIGHT)

        self.lbl_phone_status = tk.Label(status_box, text="● ТЕЛЕФОН: ПРОВЕРКА...", font=("Segoe UI", 9, "bold"),
                                         bg="#1e293b", fg="#fbbf24", padx=10, pady=4)
        self.lbl_phone_status.pack(side=tk.LEFT, padx=4)

        self.lbl_driver_status = tk.Label(status_box, text="● Драйвер VRFusion: ожидание", font=("Segoe UI", 9, "bold"),
                                          bg="#1e293b", fg="#94a3b8", padx=10, pady=4)
        self.lbl_driver_status.pack(side=tk.LEFT, padx=4)

        # 2. Main Action Buttons Bar
        btn_bar = tk.Frame(self.root, bg="#1a1d26", padx=12, pady=10)
        btn_bar.pack(fill=tk.X, padx=16, pady=(0, 10))

        self.btn_start_vr = tk.Button(btn_bar, text="▶ ЗАПУСК VR СЕССИИ", font=("Segoe UI", 10, "bold"),
                                      bg="#059669", fg="#ffffff", activebackground="#10b981", activeforeground="#ffffff",
                                      relief="flat", padx=14, pady=6, cursor="hand2", command=self.action_start_vr)
        self.btn_start_vr.pack(side=tk.LEFT, padx=3)

        self.btn_stop_vr = tk.Button(btn_bar, text="⏹ ОСТАНОВИТЬ ПОТОК", font=("Segoe UI", 10, "bold"),
                                     bg="#dc2626", fg="#ffffff", activebackground="#ef4444", activeforeground="#ffffff",
                                     relief="flat", padx=14, pady=6, cursor="hand2", command=self.action_stop_vr)
        self.btn_stop_vr.pack(side=tk.LEFT, padx=3)

        self.btn_recenter = tk.Button(btn_bar, text="🎯 ЦЕНТР ВЗГЛЯДА", font=("Segoe UI", 10, "bold"),
                                      bg="#2563eb", fg="#ffffff", activebackground="#3b82f6", activeforeground="#ffffff",
                                      relief="flat", padx=12, pady=6, cursor="hand2", command=self.action_recenter)
        self.btn_recenter.pack(side=tk.LEFT, padx=3)

        self.btn_flip180 = tk.Button(btn_bar, text="🔄 РАЗВЕРНУТЬ НА 180°", font=("Segoe UI", 10, "bold"),
                                     bg="#7c3aed", fg="#ffffff", activebackground="#8b5cf6", activeforeground="#ffffff",
                                     relief="flat", padx=12, pady=6, cursor="hand2", command=self.action_flip_180)
        self.btn_flip180.pack(side=tk.LEFT, padx=3)

        self.btn_calib_kinect = tk.Button(btn_bar, text="🧍 ЦЕНТР KINECT", font=("Segoe UI", 10, "bold"),
                                          bg="#0891b2", fg="#ffffff", activebackground="#06b6d4", activeforeground="#ffffff",
                                          relief="flat", padx=12, pady=6, cursor="hand2", command=self.action_recenter_kinect)
        self.btn_calib_kinect.pack(side=tk.LEFT, padx=3)

        # 3. Two-Column Body
        body = tk.Frame(self.root, bg="#121318")
        body.pack(fill=tk.BOTH, expand=True, padx=16)

        # Left Column: Display & Optics
        col_left = ttk.Frame(body, style="Card.TFrame", padding=14)
        col_left.pack(side=tk.LEFT, fill=tk.BOTH, expand=True, padx=(0, 6))

        ttk.Label(col_left, text="ОПТИКА И ЛИНЗЫ (ДИСПЛЕЙ)", style="Section.TLabel").pack(anchor="w", pady=(0, 10))

        # Scale Slider
        self._create_slider_row(
            col_left, "Масштаб глаз (Zoom / FOV):", 0.50, 1.50, 1.00,
            unit="%", factor=100, format_str="{:.0f}%",
            on_change=self._on_scale_slider, var_name="scale_var", lbl_name="scale_val_lbl"
        )
        scale_presets = tk.Frame(col_left, bg="#1a1d26")
        scale_presets.pack(fill=tk.X, pady=(2, 10))
        for s_val in [0.85, 0.95, 1.00, 1.05, 1.15, 1.25]:
            b = tk.Button(scale_presets, text=f"{int(s_val*100)}%", font=("Segoe UI", 8),
                          bg="#2d3345", fg="#cbd5e1", relief="flat", padx=6, pady=2, cursor="hand2",
                          command=lambda v=s_val: self.set_scale_value(v))
            b.pack(side=tk.LEFT, padx=2)

        # Vertical Offset Y Slider
        self._create_slider_row(
            col_left, "Смещение по вертикали (Offset Y):", -300, 300, 0,
            unit="px", factor=1, format_str="{:+d} px",
            on_change=self._on_offset_slider, var_name="offset_var", lbl_name="offset_val_lbl"
        )
        offset_presets = tk.Frame(col_left, bg="#1a1d26")
        offset_presets.pack(fill=tk.X, pady=(2, 10))
        for off_val in [-100, -50, 0, 50, 100]:
            b = tk.Button(offset_presets, text=f"{off_val:+d}", font=("Segoe UI", 8),
                          bg="#2d3345", fg="#cbd5e1", relief="flat", padx=6, pady=2, cursor="hand2",
                          command=lambda v=off_val: self.set_offset_value(v))
            b.pack(side=tk.LEFT, padx=2)

        # IPD Slider
        self._create_slider_row(
            col_left, "Межзрачковое расстояние (IPD):", 55.0, 75.0, 63.0,
            unit="мм", factor=1, format_str="{:.1f} мм",
            on_change=self._on_ipd_slider, var_name="ipd_var", lbl_name="ipd_val_lbl"
        )
        ipd_presets = tk.Frame(col_left, bg="#1a1d26")
        ipd_presets.pack(fill=tk.X, pady=(2, 10))
        for ipd_val in [58.0, 60.0, 63.0, 65.0, 68.0, 70.0]:
            b = tk.Button(ipd_presets, text=f"{ipd_val:.1f} мм", font=("Segoe UI", 8),
                          bg="#2d3345", fg="#cbd5e1", relief="flat", padx=6, pady=2, cursor="hand2",
                          command=lambda v=ipd_val: self.set_ipd_value(v))
            b.pack(side=tk.LEFT, padx=2)

        # HUD Scale Slider
        self._create_slider_row(
            col_left, "Масштаб интерфейса (HUD):", 0.50, 1.50, 1.00,
            unit="%", factor=100, format_str="{:.0f}%",
            on_change=self._on_ui_scale_slider, var_name="ui_scale_var", lbl_name="ui_scale_val_lbl"
        )

        # Divider Width Slider
        self._create_slider_row(
            col_left, "Разделитель экранов (Divider):", 0, 30, 0,
            unit="px", factor=1, format_str="{:d} px",
            on_change=self._on_divider_slider, var_name="divider_var", lbl_name="divider_val_lbl"
        )

        # Right Column: Tracking, Kinect & Telemetry
        col_right = ttk.Frame(body, style="Card.TFrame", padding=14)
        col_right.pack(side=tk.RIGHT, fill=tk.BOTH, expand=True, padx=(6, 0))

        ttk.Label(col_right, text="ТРЕКИНГ И СТОРОНЫ ТЕЛА", style="Section.TLabel").pack(anchor="w", pady=(0, 10))

        toggles_frame = tk.Frame(col_right, bg="#1a1d26")
        toggles_frame.pack(fill=tk.X, pady=(0, 8))

        self.btn_roll = tk.Button(toggles_frame, text="НАКЛОН (ROLL): СТАНДАРТ", font=("Segoe UI", 9, "bold"),
                                  bg="#065f46", fg="#34d399", relief="flat", padx=8, pady=5, cursor="hand2",
                                  command=self.action_toggle_roll)
        self.btn_roll.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 4))

        self.btn_mirror = tk.Button(toggles_frame, text="СТОРОНЫ KINECT: ПРЯМЫЕ", font=("Segoe UI", 9, "bold"),
                                    bg="#0e7490", fg="#38bdf8", relief="flat", padx=8, pady=5, cursor="hand2",
                                    command=self.action_toggle_kinect_mirror)
        self.btn_mirror.pack(side=tk.RIGHT, fill=tk.X, expand=True, padx=(4, 0))

        toggles_frame2 = tk.Frame(col_right, bg="#1a1d26")
        toggles_frame2.pack(fill=tk.X, pady=(0, 12))

        self.btn_hud = tk.Button(toggles_frame2, text="ИНФО ЭКРАНА (HUD)", font=("Segoe UI", 9, "bold"),
                                 bg="#1e293b", fg="#cbd5e1", relief="flat", padx=8, pady=5, cursor="hand2",
                                 command=self.action_toggle_hud)
        self.btn_hud.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 3))

        # Legacy remote commands cannot prove or control authenticated mic capture.
        self.btn_mic = tk.Button(toggles_frame2, text="🎙 МИКРОФОН: Н/Д (основной UI)", font=("Segoe UI", 9, "bold"),
                                 bg="#1e293b", fg="#94a3b8", disabledforeground="#94a3b8", relief="flat",
                                 padx=8, pady=5, cursor="arrow", state=tk.DISABLED, command=self.action_toggle_mic)
        self.btn_mic.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(3, 3))

        btn_reset = tk.Button(toggles_frame2, text="↺ СБРОС", font=("Segoe UI", 9, "bold"),
                              bg="#374151", fg="#f87171", relief="flat", padx=8, pady=5, cursor="hand2",
                              command=self.action_reset_defaults)
        btn_reset.pack(side=tk.RIGHT, fill=tk.X, expand=True, padx=(3, 0))

        # Telemetry Card
        telem_card = tk.LabelFrame(col_right, text=" ЖИВАЯ ТЕЛЕМЕТРИЯ ШЛЕМА ", font=("Segoe UI", 9, "bold"),
                                   bg="#121318", fg="#38bdf8", padx=12, pady=10, bd=1, relief="solid")
        telem_card.pack(fill=tk.X, pady=(0, 10))

        row1 = tk.Frame(telem_card, bg="#121318")
        row1.pack(fill=tk.X, pady=2)
        tk.Label(row1, text="Yaw (Курс):", font=("Segoe UI", 9), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_yaw = tk.Label(row1, text="—", font=("Segoe UI", 10, "bold"), bg="#121318", fg="#00e676")
        self.lbl_yaw.pack(side=tk.RIGHT)

        row2 = tk.Frame(telem_card, bg="#121318")
        row2.pack(fill=tk.X, pady=2)
        tk.Label(row2, text="Pitch (Тангаж вверх/вниз):", font=("Segoe UI", 9), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_pitch = tk.Label(row2, text="—", font=("Segoe UI", 10, "bold"), bg="#121318", fg="#00e676")
        self.lbl_pitch.pack(side=tk.RIGHT)

        row3 = tk.Frame(telem_card, bg="#121318")
        row3.pack(fill=tk.X, pady=2)
        tk.Label(row3, text="Roll (Наклон влево/вправо):", font=("Segoe UI", 9), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_roll = tk.Label(row3, text="—", font=("Segoe UI", 10, "bold"), bg="#121318", fg="#00e676")
        self.lbl_roll.pack(side=tk.RIGHT)

        row4 = tk.Frame(telem_card, bg="#121318")
        row4.pack(fill=tk.X, pady=3)
        tk.Label(row4, text="Батарея S21 FE:", font=("Segoe UI", 9), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_batt = tk.Label(row4, text="—", font=("Segoe UI", 10, "bold"), bg="#121318", fg="#64748b")
        self.lbl_batt.pack(side=tk.RIGHT)

        # Kinect Control & Status Box
        kinect_card = tk.LabelFrame(col_right, text=" УПРАВЛЕНИЕ KINECT 360 & FBT ", font=("Segoe UI", 9, "bold"),
                                    bg="#121318", fg="#38bdf8", padx=12, pady=8, bd=1, relief="solid")
        kinect_card.pack(fill=tk.X, pady=(0, 6))

        # Status row
        k_row1 = tk.Frame(kinect_card, bg="#121318")
        k_row1.pack(fill=tk.X, pady=1)
        tk.Label(k_row1, text="Статус человека:", font=("Segoe UI", 9), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_kinect_status = tk.Label(k_row1, text="Ожидание скелета...", font=("Segoe UI", 9, "bold"), bg="#121318", fg="#fbbf24")
        self.lbl_kinect_status.pack(side=tk.RIGHT)

        # Mode & Auto-tilt toggle row
        k_mode_row = tk.Frame(kinect_card, bg="#121318")
        k_mode_row.pack(fill=tk.X, pady=(4, 4))
        self.btn_kinect_mode = tk.Button(k_mode_row, text="РЕЖИМ: СТОЯ (FBT)", font=("Segoe UI", 9, "bold"),
                                         bg="#059669", fg="#ffffff", activebackground="#10b981", activeforeground="#ffffff",
                                         relief="flat", padx=6, pady=4, cursor="hand2", command=self.action_toggle_kinect_seated)
        self.btn_kinect_mode.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 2))

        self.btn_auto_tilt = tk.Button(k_mode_row, text="🎯 АВТО-ФОКУС: ВКЛ", font=("Segoe UI", 9, "bold"),
                                       bg="#1d4ed8", fg="#93c5fd", activebackground="#2563eb", activeforeground="#ffffff",
                                       relief="flat", padx=6, pady=4, cursor="hand2", command=self.action_toggle_kinect_auto_tilt)
        self.btn_auto_tilt.pack(side=tk.RIGHT, fill=tk.X, expand=True, padx=(2, 0))

        # Motor lock toggle row
        k_lock_row = tk.Frame(kinect_card, bg="#121318")
        k_lock_row.pack(fill=tk.X, pady=(0, 4))
        self.btn_motor_lock = tk.Button(k_lock_row, text="🔓 МОТОР KINECT: РАЗРЕШЁН", font=("Segoe UI", 8, "bold"),
                                        bg="#065f46", fg="#34d399", activebackground="#047857", activeforeground="#ffffff",
                                        relief="flat", padx=6, pady=3, cursor="hand2", command=self.action_toggle_motor_lock)
        self.btn_motor_lock.pack(fill=tk.X, expand=True)

        # Tilt motor controls
        k_tilt_header = tk.Frame(kinect_card, bg="#121318")
        k_tilt_header.pack(fill=tk.X, pady=(2, 1))
        tk.Label(k_tilt_header, text="Угол наклона (-27°..+27°):", font=("Segoe UI", 9), bg="#121318", fg="#cbd5e1").pack(side=tk.LEFT)
        self.lbl_tilt_val = tk.Label(k_tilt_header, text="0°", font=("Segoe UI", 9, "bold"), bg="#121318", fg="#00e676")
        self.lbl_tilt_val.pack(side=tk.RIGHT)

        # Real-time Accelerometer & Physical Tilt display
        k_acc_row = tk.Frame(kinect_card, bg="#121318")
        k_acc_row.pack(fill=tk.X, pady=(0, 2))
        tk.Label(k_acc_row, text="Акселерометр G:", font=("Segoe UI", 8), bg="#121318", fg="#94a3b8").pack(side=tk.LEFT)
        self.lbl_kinect_acc = tk.Label(k_acc_row, text="X:0.00 Y:-1.00 Z:0.00 (Roll:0.0°)", font=("Segoe UI", 8, "bold"), bg="#121318", fg="#38bdf8")
        self.lbl_kinect_acc.pack(side=tk.RIGHT)

        k_tilt_btns = tk.Frame(kinect_card, bg="#121318")
        k_tilt_btns.pack(fill=tk.X, pady=(2, 4))
        b_t_up = tk.Button(k_tilt_btns, text="⬆ Наклон +3°", font=("Segoe UI", 8, "bold"),
                           bg="#2563eb", fg="#ffffff", relief="flat", padx=6, pady=3, cursor="hand2",
                           command=self.action_kinect_tilt_up)
        b_t_up.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 2))

        b_t_zero = tk.Button(k_tilt_btns, text="⬌ 0° Горизонт", font=("Segoe UI", 8, "bold"),
                             bg="#334155", fg="#cbd5e1", relief="flat", padx=6, pady=3, cursor="hand2",
                             command=self.action_kinect_tilt_zero)
        b_t_zero.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=2)

        b_t_down = tk.Button(k_tilt_btns, text="⬇ Наклон -3°", font=("Segoe UI", 8, "bold"),
                             bg="#2563eb", fg="#ffffff", relief="flat", padx=6, pady=3, cursor="hand2",
                             command=self.action_kinect_tilt_down)
        b_t_down.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(2, 0))

        # Height offset controls
        k_h_header = tk.Frame(kinect_card, bg="#121318")
        k_h_header.pack(fill=tk.X, pady=(4, 1))
        tk.Label(k_h_header, text="Смещение высоты / роста:", font=("Segoe UI", 9), bg="#121318", fg="#cbd5e1").pack(side=tk.LEFT)
        self.lbl_h_val = tk.Label(k_h_header, text="+0.00 м", font=("Segoe UI", 9, "bold"), bg="#121318", fg="#00e676")
        self.lbl_h_val.pack(side=tk.RIGHT)

        k_h_btns = tk.Frame(kinect_card, bg="#121318")
        k_h_btns.pack(fill=tk.X, pady=(2, 4))
        b_h_up = tk.Button(k_h_btns, text="Выше (+5 см)", font=("Segoe UI", 8, "bold"),
                           bg="#0284c7", fg="#ffffff", relief="flat", padx=6, pady=3, cursor="hand2",
                           command=self.action_kinect_height_up)
        b_h_up.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 2))

        b_h_zero = tk.Button(k_h_btns, text="Сброс (0)", font=("Segoe UI", 8, "bold"),
                             bg="#334155", fg="#cbd5e1", relief="flat", padx=6, pady=3, cursor="hand2",
                             command=self.action_kinect_height_zero)
        b_h_zero.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=2)

        b_h_down = tk.Button(k_h_btns, text="Ниже (-5 см)", font=("Segoe UI", 8, "bold"),
                             bg="#0284c7", fg="#ffffff", relief="flat", padx=6, pady=3, cursor="hand2",
                             command=self.action_kinect_height_down)
        b_h_down.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(2, 0))

        # Camera passthrough & preview window controls
        k_cam_row = tk.Frame(kinect_card, bg="#121318")
        k_cam_row.pack(fill=tk.X, pady=(4, 2))
        self.btn_cam_mode = tk.Button(k_cam_row, text="📷 КАМЕРА: ВЫКЛ", font=("Segoe UI", 8, "bold"),
                                      bg="#00838f", fg="#ffffff", activebackground="#00acc1", activeforeground="#ffffff",
                                      relief="flat", padx=6, pady=3, cursor="hand2", command=self.action_toggle_cam_mode)
        self.btn_cam_mode.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 2))

        self.btn_cam_preview = tk.Button(k_cam_row, text="🪟 ОКНО КАМЕРЫ", font=("Segoe UI", 8, "bold"),
                                         bg="#0891b2", fg="#ffffff", activebackground="#06b6d4", activeforeground="#ffffff",
                                         relief="flat", padx=6, pady=3, cursor="hand2", command=self.action_toggle_cam_preview)
        self.btn_cam_preview.pack(side=tk.RIGHT, fill=tk.X, expand=True, padx=(2, 0))

        # Rust VR Overlay (Proximity Radar, Floor Grid & Kinect Camera in VR)
        k_vr_row = tk.Frame(kinect_card, bg="#121318")
        k_vr_row.pack(fill=tk.X, pady=(4, 2))
        self.radar_mode = 1
        self.floor_mode = 1
        self.cam_vr_on = False
        self.btn_vr_radar = tk.Button(k_vr_row, text="🛡️ РАДАР В VR: АВТО", font=("Segoe UI", 8, "bold"),
                                      bg="#0f766e", fg="#ffffff", relief="flat", padx=4, pady=3, cursor="hand2",
                                      command=self.action_toggle_vr_radar)
        self.btn_vr_radar.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=(0, 2))

        self.btn_vr_floor = tk.Button(k_vr_row, text="🌐 ПОЛ В VR: АВТО", font=("Segoe UI", 8, "bold"),
                                      bg="#0f766e", fg="#ffffff", relief="flat", padx=4, pady=3, cursor="hand2",
                                      command=self.action_toggle_vr_floor)
        self.btn_vr_floor.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=2)

        self.btn_vr_cam = tk.Button(k_vr_row, text="🎥 КАМЕРА В VR: ВЫКЛ", font=("Segoe UI", 8, "bold"),
                                    bg="#334155", fg="#ffffff", relief="flat", padx=4, pady=3, cursor="hand2",
                                    command=self.action_toggle_vr_cam)
        self.btn_vr_cam.pack(side=tk.RIGHT, fill=tk.X, expand=True, padx=(2, 0))

        self.lbl_obs_dist = tk.Label(kinect_card, text="Радар: нет свежих данных", font=("Segoe UI", 8, "bold"),
                                     bg="#121318", fg="#94a3b8", anchor="w")
        self.lbl_obs_dist.pack(fill=tk.X, pady=(2, 0))

        # 4. Bottom Activity Log
        log_frame = tk.Frame(self.root, bg="#1a1d26", padx=12, pady=6)
        log_frame.pack(fill=tk.X, padx=16, pady=(10, 16))

        tk.Label(log_frame, text="ЖУРНАЛ:", font=("Segoe UI", 8, "bold"), bg="#1a1d26", fg="#64748b").pack(side=tk.LEFT)
        self.lbl_log = tk.Label(log_frame, text="Панель запущена и готова к работе.", font=("Segoe UI", 9), bg="#1a1d26", fg="#94a3b8")
        self.lbl_log.pack(side=tk.LEFT, padx=8)

    def _create_slider_row(self, parent, label_text, min_val, max_val, default_val,
                           unit, factor, format_str, on_change, var_name, lbl_name):
        f = tk.Frame(parent, bg="#1a1d26")
        f.pack(fill=tk.X, pady=(4, 2))

        lbl = ttk.Label(f, text=label_text, style="Label.TLabel")
        lbl.pack(side=tk.LEFT)

        val_lbl = ttk.Label(f, text=format_str.format(default_val * factor if factor != 1 else default_val),
                            style="Value.TLabel")
        val_lbl.pack(side=tk.RIGHT)
        setattr(self, lbl_name, val_lbl)

        var = tk.DoubleVar(value=default_val)
        setattr(self, var_name, var)

        scale = ttk.Scale(parent, from_=min_val, to=max_val, variable=var,
                          orient=tk.HORIZONTAL, style="Horizontal.TScale",
                          command=lambda v: on_change(float(v), factor, format_str, val_lbl))
        scale.pack(fill=tk.X, pady=(0, 2))

    # ════════════════════════════════════════════════════════════════
    # Sliders
    # ════════════════════════════════════════════════════════════════
    def _on_scale_slider(self, val, factor, fmt, lbl):
        lbl.config(text=fmt.format(val * factor))
        if self._scale_job:
            self.root.after_cancel(self._scale_job)
        self._scale_job = self.root.after(40, lambda: self._send_scale(val))

    def set_scale_value(self, val):
        self.scale_var.set(val)
        self.scale_val_lbl.config(text=f"{int(val*100)}%")
        self._send_scale(val)

    def _send_scale(self, val):
        val_clamped = round(val, 2)
        self.send_phone_command(f"SCALE {val_clamped}")
        self.log(f"Масштаб линз: {int(val_clamped*100)}%")

    def _on_offset_slider(self, val, factor, fmt, lbl):
        int_val = int(round(val))
        lbl.config(text=fmt.format(int_val))
        if self._offset_job:
            self.root.after_cancel(self._offset_job)
        self._offset_job = self.root.after(40, lambda: self._send_offset(int_val))

    def set_offset_value(self, val):
        self.offset_var.set(val)
        self.offset_val_lbl.config(text=f"{val:+d} px")
        self._send_offset(val)

    def _send_offset(self, val):
        self.send_phone_command(f"OFFSET_Y {val}")
        self.log(f"Смещение Y: {val:+d} px")

    def _on_ipd_slider(self, val, factor, fmt, lbl):
        clamped = round(val, 1)
        lbl.config(text=fmt.format(clamped))
        if self._ipd_job:
            self.root.after_cancel(self._ipd_job)
        self._ipd_job = self.root.after(40, lambda: self._send_ipd(clamped))

    def set_ipd_value(self, val):
        self.ipd_var.set(val)
        self.ipd_val_lbl.config(text=f"{val:.1f} мм")
        self._send_ipd(val)

    def _send_ipd(self, val_mm):
        val_meters = val_mm / 1000.0
        self.send_driver_command(f"SET_IPD {val_meters:.4f}")
        self.send_driver_command("SET_IPD_SHIFT 0")
        self.send_phone_command(f"IPD {val_mm:.1f}")
        self.log(f"IPD (3D стереобаза SteamVR): {val_mm:.1f} мм")

    def _on_ui_scale_slider(self, val, factor, fmt, lbl):
        lbl.config(text=fmt.format(val * factor))
        if self._ui_scale_job:
            self.root.after_cancel(self._ui_scale_job)
        self._ui_scale_job = self.root.after(40, lambda: self._send_ui_scale(val))

    def _send_ui_scale(self, val):
        val_clamped = round(val, 2)
        self.send_phone_command(f"UI_SCALE {val_clamped}")
        self.log(f"Масштаб HUD: {int(val_clamped*100)}%")

    def _on_divider_slider(self, val, factor, fmt, lbl):
        int_val = int(round(val))
        lbl.config(text=fmt.format(int_val))
        if self._divider_job:
            self.root.after_cancel(self._divider_job)
        self._divider_job = self.root.after(40, lambda: self._send_divider(int_val))

    def _send_divider(self, val):
        self.send_phone_command(f"DIVIDER {val}")
        self.log(f"Ширина разделителя: {val} px")

    # ════════════════════════════════════════════════════════════════
    # Button Actions (Instant Visual Feedback)
    # ════════════════════════════════════════════════════════════════
    def _session_command(self, stop=False):
        script = os.path.join(VR_DIR, "Stop_VR_Session.bat" if stop else "Start_VR_Session.bat")
        if not os.path.isfile(script):
            raise FileNotFoundError(script)
        cmd = os.path.join(os.environ.get("SystemRoot", r"C:\Windows"), "System32", "cmd.exe")
        return [cmd, "/d", "/c", script]

    def _sync_session_buttons(self):
        # A launcher process is not proof of an active stream. It is only the
        # exact request owned by this panel, and remains owned until reaped.
        enabled = self.polling_active
        self.btn_start_vr.config(state=tk.NORMAL if enabled and self.start_process is None and self.stop_result is None else tk.DISABLED)
        self.btn_stop_vr.config(state=tk.NORMAL if enabled and self.stop_result is None else tk.DISABLED)

    def _poll_start_result(self, own_start):
        # A delayed callback must never reap or change the status of a newer
        # launch request. Poll only the exact child created by this panel.
        if self.start_process is not own_start:
            return
        code = own_start.poll()
        if code is None:
            self.root.after(150, lambda: self._poll_start_result(own_start))
            return
        report = not self._start_stop_requested
        self.start_process = None
        self._start_stop_requested = False
        self._sync_session_buttons()
        # Explicit Stop owns its own outcome, even if the Start child exits
        # fractionally later. Exit zero alone is not a startup/stream receipt.
        if report:
            if code == 0:
                self.log("Процесс запуска завершился (код 0). Активный поток не подтверждён.")
            else:
                self.log(f"Процесс запуска завершился с ошибкой (код {code}). Проверьте консоль запуска.")

    def action_start_vr(self):
        if self.stop_result is not None:
            self.log("Дождитесь результата остановки")
            return
        if self.start_process is not None:
            return
        if self.adb_target and not self.adb_wifi_host and not self.serial:
            self.log("Выбранное ADB-устройство пока не подключено")
            return
        try:
            command = self._session_command()
            env = dict(os.environ)
            if self.serial:
                env["VRFUSION_ADB_SERIAL"] = self.serial
            else:
                env.pop("VRFUSION_ADB_SERIAL", None)
            if self.adb_wifi_host and (not self.serial or ":" in self.serial):
                env["VRFUSION_PHONE_IP"] = self.adb_wifi_host
            else:
                env.pop("VRFUSION_PHONE_IP", None)
            own_start = subprocess.Popen(command, cwd=VR_DIR, env=env)
        except OSError as exc:
            self.log(f"Не удалось запустить VR-сессию: {exc}")
            return
        self.start_process = own_start
        self._start_stop_requested = False
        self._sync_session_buttons()
        self.log("Запрошен запуск VR-сессии")
        self.root.after(150, lambda: self._poll_start_result(own_start))

    def action_stop_vr(self):
        if self.stop_result is not None:
            return
        try:
            command = self._session_command(stop=True)
        except OSError as exc:
            self.log(f"Не удалось вызвать остановку VR-сессии: {exc}")
            return
        result = self.stop_result = queue.Queue(maxsize=1)
        own_start = self.start_process
        self._sync_session_buttons()
        self.log("Останавливаю поток VRFusion…")

        def stop():
            try:
                for attempt in range(3):
                    completed = subprocess.run(
                        command, cwd=VR_DIR, capture_output=True, text=True, errors="replace",
                        timeout=STOP_WAIT_SECONDS, creationflags=CREATE_NO_WINDOW,
                    )
                    outcome = _stop_outcome(completed.returncode, completed.stdout)
                    if outcome != "idle" or own_start is None or own_start.poll() is not None:
                        result.put(outcome)
                        return
                    # A Start requested in this window may not have registered yet.
                    if attempt < 2:
                        time.sleep(0.35)
                result.put("pending")
            except subprocess.TimeoutExpired:
                result.put("timeout")
            except OSError:
                result.put("failed")

        try:
            threading.Thread(target=stop, daemon=True).start()
        except (OSError, RuntimeError) as exc:
            self.stop_result = None
            self._sync_session_buttons()
            self.log(f"Не удалось запустить остановку VR-сессии: {exc}")
            return
        if own_start is not None:
            self._start_stop_requested = True
        self.root.after(70, lambda: self._poll_stop_result(result))

    def _poll_stop_result(self, result):
        if self.stop_result is not result:
            return
        try:
            outcome = result.get_nowait()
        except queue.Empty:
            self.root.after(70, lambda: self._poll_stop_result(result))
            return
        self.stop_result = None
        self._sync_session_buttons()
        self.log({
            "stopped": "Поток остановлен. SteamVR не закрывался.",
            "idle": "Нет управляемой сессии VRFusion.",
            "timeout": "Нет подтверждения остановки. Проверьте поток.",
            "pending": "Запуск не подтвердился, остановка пока не проверена.",
            "failed": "Не удалось подтвердить остановку потока.",
        }[outcome])

    def action_recenter(self):
        self.send_phone_command("RECENTER")
        orig_text = self.btn_recenter.cget("text")
        self.btn_recenter.config(text="✓ СЦЕНТРИРОВАНО!", bg="#059669")
        self.root.after(600, lambda: self.btn_recenter.config(text=orig_text, bg="#2563eb"))
        self.log("Центрирование взгляда: строго прямо 0°.")

    def action_flip_180(self):
        self.flip_180 = not self.flip_180
        self.send_phone_command("FLIP_180")
        if self.flip_180:
            self.btn_flip180.config(text="🔄 ВЗГЛЯД: РАЗВЕРНУТ 180°", bg="#b91c1c")
            self.log("Взгляд развернут на 180°.")
        else:
            self.btn_flip180.config(text="🔄 РАЗВЕРНУТЬ НА 180°", bg="#7c3aed")
            self.log("Взгляд возвращен в стандартное направление 0°.")

    def action_toggle_roll(self):
        self.roll_inv = not self.roll_inv
        self.send_phone_command("SET_ROLL 1" if self.roll_inv else "SET_ROLL 0")
        if self.roll_inv:
            self.btn_roll.config(text="НАКЛОН (ROLL): ИНВЕРСИЯ", bg="#c2410c", fg="#fdba74")
            self.log("Инверсия наклона головы (Roll) ВКЛЮЧЕНА.")
        else:
            self.btn_roll.config(text="НАКЛОН (ROLL): СТАНДАРТ", bg="#065f46", fg="#34d399")
            self.log("Наклон головы (Roll): СТАНДАРТНЫЙ режим.")

    def action_toggle_kinect_mirror(self):
        self.kinect_mirror = not self.kinect_mirror
        self.send_driver_command("SET_KINECT_MIRROR 1" if self.kinect_mirror else "SET_KINECT_MIRROR 0")
        if self.kinect_mirror:
            self.btn_mirror.config(text="СТОРОНЫ KINECT: ЗЕРКАЛЬНЫЕ", bg="#7e22ce", fg="#e9d5ff")
            self.log("Стороны Kinect переключены: ЗЕРКАЛЬНЫЙ РЕЖИМ.")
        else:
            self.btn_mirror.config(text="СТОРОНЫ KINECT: ПРЯМЫЕ", bg="#0e7490", fg="#38bdf8")
            self.log("Стороны Kinect переключены: ПРЯМОЙ РЕЖИМ (1:1).")

    def action_recenter_kinect(self):
        self.send_driver_command("RECENTER_KINECT")
        orig_text = self.btn_calib_kinect.cget("text")
        self.btn_calib_kinect.config(text="✓ KINECT СЦЕНТРИРОВАН!", bg="#059669")
        self.root.after(600, lambda: self.btn_calib_kinect.config(text=orig_text, bg="#0891b2"))
        self.log("Центр Kinect 360 зафиксирован в точке стояния!")

    def action_toggle_mic(self):
        self.log(LEGACY_MIC_UNAVAILABLE)

    def action_toggle_hud(self):
        self.send_phone_command("TOGGLE_HUD")
        orig_text = self.btn_hud.cget("text")
        self.btn_hud.config(text="✓ HUD ПЕРЕКЛЮЧЕН", bg="#059669")
        self.root.after(600, lambda: self.btn_hud.config(text=orig_text, bg="#1e293b"))
        self.log("Интерфейс на экране телефона переключен.")

    def action_reset_defaults(self):
        self.send_phone_command("RESET")
        self.scale_var.set(1.0)
        self.scale_val_lbl.config(text="100%")
        self.offset_var.set(0)
        self.offset_val_lbl.config(text="+0 px")
        self.ipd_var.set(63.0)
        self.ipd_val_lbl.config(text="63.0 мм")
        self.ui_scale_var.set(1.0)
        self.ui_scale_val_lbl.config(text="100%")
        self.divider_var.set(0)
        self.divider_val_lbl.config(text="0 px")
        self.roll_inv = False
        self.flip_180 = False
        self.kinect_mirror = False
        self.btn_roll.config(text="НАКЛОН (ROLL): СТАНДАРТ", bg="#065f46", fg="#34d399")
        self.btn_flip180.config(text="🔄 РАЗВЕРНУТЬ НА 180°", bg="#7c3aed")
        self.btn_mirror.config(text="СТОРОНЫ KINECT: ПРЯМЫЕ", bg="#0e7490", fg="#38bdf8")
        self.send_driver_command("SET_IPD 0.0630")
        self.send_driver_command("SET_IPD_SHIFT 0")
        self.send_driver_command("SET_KINECT_MIRROR 0")
        self.send_driver_command("KINECT_TILT_ZERO")
        self.send_driver_command("SET_KINECT_SEATED 0")
        self.send_driver_command("KINECT_HEIGHT_ZERO")
        self.log("Все параметры сброшены к значениям по умолчанию.")

    def action_toggle_motor_lock(self):
        self.kinect_motor_locked = not self.kinect_motor_locked
        self.send_driver_command("TOGGLE_KINECT_MOTOR_LOCK")
        if self.kinect_motor_locked:
            self.btn_motor_lock.config(text="🔒 МОТОР KINECT: ЗАБЛОКИРОВАН", bg="#7f1d1d", fg="#fca5a5")
            self.log("Мотор Kinect заблокирован (защита от случайных движений и перезагрузок).")
        else:
            self.btn_motor_lock.config(text="🔓 МОТОР KINECT: РАЗРЕШЁН", bg="#065f46", fg="#34d399")
            self.log("Мотор Kinect разблокирован (плавное управление наклоном разрешено).")

    def action_kinect_tilt_up(self):
        if self.kinect_motor_locked:
            self.log("Мотор Kinect заблокирован! Разблокируйте его для изменения угла.")
            return
        self.send_driver_command("KINECT_TILT_UP")
        self.log("Kinect 360: Наклон мотора вверх (+3°).")

    def action_kinect_tilt_down(self):
        if self.kinect_motor_locked:
            self.log("Мотор Kinect заблокирован! Разблокируйте его для изменения угла.")
            return
        self.send_driver_command("KINECT_TILT_DOWN")
        self.log("Kinect 360: Наклон мотора вниз (-3°).")

    def action_kinect_tilt_zero(self):
        if self.kinect_motor_locked:
            self.log("Мотор Kinect заблокирован! Разблокируйте его для изменения угла.")
            return
        self.send_driver_command("KINECT_TILT_ZERO")
        self.log("Kinect 360: Плавный возврат в горизонт (0°)...")

    def action_toggle_kinect_seated(self):
        self.kinect_seated = not self.kinect_seated
        self.send_driver_command("SET_KINECT_SEATED 1" if self.kinect_seated else "SET_KINECT_SEATED 0")
        if self.kinect_seated:
            self.btn_kinect_mode.config(text="РЕЖИМ: СИДЯ (SEATED / ВЕРХ ТЕЛА)", bg="#c026d3")
            self.log("Kinect 360: Режим СИДЯ (отслеживается голова, руки, позвоночник).")
        else:
            self.btn_kinect_mode.config(text="РЕЖИМ: СТОЯ (ПОЛНЫЙ FBT)", bg="#059669")
            self.log("Kinect 360: Режим СТОЯ (полный трекинг 10 суставов тела).")

    def action_kinect_height_up(self):
        self.send_driver_command("KINECT_HEIGHT_UP")
        self.log("Kinect 360: Высота пола / трекеров увеличена (+5 см).")

    def action_kinect_height_down(self):
        self.send_driver_command("KINECT_HEIGHT_DOWN")
        self.log("Kinect 360: Высота пола / трекеров уменьшена (-5 см).")

    def action_kinect_height_zero(self):
        self.send_driver_command("KINECT_HEIGHT_ZERO")
        self.log("Kinect 360: Смещение высоты сброшено (0 см).")

    def action_toggle_kinect_auto_tilt(self):
        self.kinect_auto_tilt = not self.kinect_auto_tilt
        self.send_driver_command("SET_KINECT_AUTO_TILT 1" if self.kinect_auto_tilt else "SET_KINECT_AUTO_TILT 0")
        if self.kinect_auto_tilt:
            self.btn_auto_tilt.config(text="🎯 АВТО-ФОКУС: ВКЛ", bg="#1d4ed8", fg="#93c5fd")
            self.log("Kinect 360: Авто-фокус ВКЛ (сенсор удерживает тело и голову в кадре).")
        else:
            self.btn_auto_tilt.config(text="🎯 АВТО-ФОКУС: ВЫКЛ", bg="#334155", fg="#94a3b8")
            self.log("Kinect 360: Авто-фокус ВЫКЛ (ручной наклон).")

    def action_toggle_cam_mode(self):
        self.cam_mode = (self.cam_mode + 1) % 5
        self.send_driver_command(f"SET_CAM_MODE {self.cam_mode}")
        self.send_phone_command(f"SET_CAM_MODE {self.cam_mode}")
        names = ["ВЫКЛ", "RGB ЦВЕТ", "3D ГЛУБИНА", "IR ИК НОЧЬ", "PIP ОКНО"]
        self.btn_cam_mode.config(text=f"📷 КАМЕРА: {names[self.cam_mode]}")
        self.log(f"Режим камеры Kinect: {names[self.cam_mode]}")

    def action_toggle_cam_preview(self):
        if self.cam_preview_proc and self.cam_preview_proc.poll() is None:
            try:
                self.cam_preview_proc.terminate()
            except Exception:
                pass
            self.cam_preview_proc = None
            self.btn_cam_preview.config(text="🪟 ОКНО КАМЕРЫ", bg="#0891b2")
            self.log("Окно предпросмотра камеры Kinect закрыто.")
        else:
            ffplay_path = shutil.which("ffplay")
            if not ffplay_path:
                winget_ffplay = os.path.expandvars(r"%LOCALAPPDATA%\Microsoft\WinGet\Packages\Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe\ffmpeg-9.0.2-full_build\bin\ffplay.exe")
                if os.path.exists(winget_ffplay):
                    ffplay_path = winget_ffplay
                else:
                    ffplay_path = "ffplay"

            cmd = [
                ffplay_path,
                "-f", "rawvideo",
                "-pixel_format", "bgra",
                "-video_size", "640x480",
                "-framerate", "30",
                "-window_title", "VRFusion - Превью камеры Kinect (640x480)",
                r"\\.\pipe\vrfusion_kinect_cam"
            ]
            try:
                self.cam_preview_proc = subprocess.Popen(cmd)
                self.btn_cam_preview.config(text="🪟 ЗАКРЫТЬ КАМЕРУ", bg="#dc2626")
                self.log("Окно камеры Kinect (640x480) запущено.")
            except Exception as e:
                self.log(f"Ошибка запуска предпросмотра камеры: {e}")

    def send_overlay_command(self, cmd):
        try:
            s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            s.settimeout(0.1)
            s.sendto(cmd.encode("utf-8"), ("127.0.0.1", 9557))
            s.close()
        except Exception:
            pass

    def action_toggle_vr_radar(self):
        self.radar_mode = (getattr(self, "radar_mode", 1) + 1) % 3
        self.send_overlay_command(f"RADAR_MODE={self.radar_mode}")
        labels = ["🛡️ РАДАР В VR: ВЫКЛ", "🛡️ РАДАР В VR: АВТО", "🛡️ РАДАР В VR: ВСЕГДА"]
        colors = ["#334155", "#0f766e", "#2563eb"]
        self.btn_vr_radar.config(text=labels[self.radar_mode], bg=colors[self.radar_mode])
        self.log(f"Режим радара в VR: {labels[self.radar_mode]}")

    def action_toggle_vr_floor(self):
        self.floor_mode = (getattr(self, "floor_mode", 1) + 1) % 3
        self.send_overlay_command(f"FLOOR_MODE={self.floor_mode}")
        labels = ["🌐 ПОЛ В VR: ВЫКЛ", "🌐 ПОЛ В VR: АВТО", "🌐 ПОЛ В VR: ВСЕГДА"]
        colors = ["#334155", "#0f766e", "#2563eb"]
        self.btn_vr_floor.config(text=labels[self.floor_mode], bg=colors[self.floor_mode])
        self.log(f"Режим сетки пола в VR: {labels[self.floor_mode]}")

    def action_toggle_vr_cam(self):
        self.cam_vr_on = not getattr(self, "cam_vr_on", False)
        self.send_overlay_command(f"CAM_VR={1 if self.cam_vr_on else 0}")
        if self.cam_vr_on:
            if getattr(self, "cam_mode", 0) == 0:
                self.cam_mode = 1
                self.send_driver_command("SET_CAM_MODE 1")
            self.btn_vr_cam.config(text="🎥 КАМЕРА В VR: ВКЛ", bg="#0284c7")
            self.log("Камера Kinect в VR включена (Passthrough окно).")
        else:
            self.btn_vr_cam.config(text="🎥 КАМЕРА В VR: ВЫКЛ", bg="#334155")
            self.log("Камера Kinect в VR выключена.")

    # ════════════════════════════════════════════════════════════════
    # Communication Layer (ADB + Direct Sockets)
    # ════════════════════════════════════════════════════════════════
    def send_phone_command(self, cmd):
        # Android handles the first trimmed, uppercased verb; TCP/UDP command
        # bodies may strip CMD: first. Check each line and conservatively peel
        # repeated/case-variant prefixes for this mic-only refusal. The actual
        # non-mic command is forwarded unchanged, not normalized here.
        trim_chars = "".join(chr(c) for c in range(0x21))
        for line in cmd.splitlines():
            body = line.strip(trim_chars)
            while body[:4].upper() == "CMD:":
                body = body[4:].lstrip(trim_chars)
            parts = body.split(maxsplit=1)
            if parts and parts[0].upper() in {"TOGGLE_MIC", "MIC_ON", "MIC_OFF"}:
                self.log(LEGACY_MIC_UNAVAILABLE)
                return
        def worker():
            data = (cmd + "\n").encode("utf-8")
            # 1. Primary: Direct UDP to port 9552 (localhost for USB / ADB forward)
            try:
                s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                s.settimeout(0.1)
                s.sendto(data, ("127.0.0.1", PHONE_CMD_PORT))
                s.close()
            except Exception:
                pass

            # 2. Direct UDP to phone Wi-Fi IP (for seamless wireless communication)
            if self.phone_ip and self.phone_ip != "127.0.0.1":
                try:
                    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                    s.settimeout(0.1)
                    s.sendto(data, (self.phone_ip, PHONE_CMD_PORT))
                    s.close()
                except Exception:
                    pass

            # 3. Fast ADB Broadcast if ADB device is connected
            if os.path.exists(ADB_PATH) and self.serial:
                try:
                    subprocess.run(
                        [ADB_PATH, "-s", self.serial, "shell", "am", "broadcast",
                         "-a", "com.vrfusion.COMMAND", "-p", "com.vrfusion.tracker",
                         "--es", "cmd", f"'{cmd}'"],
                        capture_output=True, timeout=1.5, creationflags=CREATE_NO_WINDOW
                    )
                except Exception:
                    pass

            # 4. Direct TCP localhost
            try:
                s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                s.settimeout(0.1)
                s.connect(("127.0.0.1", PHONE_CMD_PORT))
                s.sendall(data)
                s.close()
            except Exception:
                pass

            # 5. Direct TCP to phone Wi-Fi IP
            if self.phone_ip and self.phone_ip != "127.0.0.1":
                try:
                    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                    s.settimeout(0.1)
                    s.connect((self.phone_ip, PHONE_CMD_PORT))
                    s.sendall(data)
                    s.close()
                except Exception:
                    pass

        threading.Thread(target=worker, daemon=True).start()

    def send_driver_command(self, cmd):
        def worker():
            try:
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
                    s.settimeout(0.3)
                    s.connect(("127.0.0.1", DRIVER_CMD_PORT))
                    s.send(cmd.encode("utf-8"))
                    resp = s.recv(1024)
                resp_str = resp.decode("utf-8", errors="ignore")
                if resp_str.startswith("STAT:"):
                    self._parse_stat(resp_str)
            except Exception:
                pass

        threading.Thread(target=worker, daemon=True).start()

    # ════════════════════════════════════════════════════════════════
    # Telemetry Poller
    # ════════════════════════════════════════════════════════════════
    def _telemetry_worker(self):
        adb_check_counter = 3
        next_adb_attempt = 0.0
        adb_backoff = 2.0
        while self.polling_active:
            # 1. Query SteamVR driver via UDP port 9555
            resp_str = ""
            try:
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as d:
                    d.settimeout(0.3)
                    d.connect(("127.0.0.1", DRIVER_CMD_PORT))
                    d.send(b"GET_STAT")
                    resp_str = d.recv(1024).decode("utf-8", errors="ignore")
            except OSError:
                pass
            driver_ok = self._parse_stat(resp_str)

            # Poll real phone battery every 5 seconds via ADB
            now_t = time.time()
            if self.serial and os.path.exists(ADB_PATH) and (now_t - self._last_batt_poll >= 5.0):
                self._last_batt_poll = now_t
                try:
                    bres = subprocess.run([ADB_PATH, "-s", self.serial, "shell", "dumpsys", "battery"],
                                          capture_output=True, text=True, timeout=1.5, creationflags=CREATE_NO_WINDOW)
                    if bres.returncode == 0 and bres.stdout:
                        lvl = None
                        chg = False
                        for bline in bres.stdout.splitlines():
                            bline = bline.strip()
                            if bline.startswith("level:"):
                                lvl = int(bline.split(":", 1)[1].strip())
                            elif ("AC powered: true" in bline or "USB powered: true" in bline or "Wireless powered: true" in bline):
                                chg = True
                        if lvl is not None:
                            self.batt = lvl
                            self.batt_charging = chg
                            if driver_ok:
                                try:
                                    bs = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                                    bs.settimeout(0.1)
                                    bs.sendto(f"PHONE_BATT {lvl} {1 if chg else 0}".encode("utf-8"), ("127.0.0.1", DRIVER_CMD_PORT))
                                    bs.close()
                                except Exception:
                                    pass
                except Exception:
                    pass

            # If driver reports active IMU stream, phone is definitively online
            if getattr(self, 'imu_alive', False):
                self.is_connected = True
                if self.connection_type == "NONE":
                    self.connection_type = "WI-FI"

            # 2. Reconnect only the configured endpoint on this background thread.
            adb_check_counter += 1
            if adb_check_counter >= 4:
                adb_check_counter = 0
                self.serial = None
                if os.path.isfile(ADB_PATH):
                    try:
                        res = subprocess.run([ADB_PATH, "devices"], capture_output=True, text=True,
                                             timeout=1.5, creationflags=CREATE_NO_WINDOW)
                        if res.returncode == 0:
                            self.serial = _adb_serial_for_phone(
                                res.stdout, self.adb_wifi_host or "", self.adb_target
                            )
                            self.adb_waiting_for_auth = any(
                                line.split()[:2] == [self.adb_target, "unauthorized"]
                                for line in res.stdout.splitlines()
                            )
                            if self.serial:
                                adb_backoff = 2.0
                                next_adb_attempt = 0.0
                            elif self.adb_wifi_host and not self.adb_waiting_for_auth:
                                now = time.monotonic()
                                if now >= next_adb_attempt:
                                    next_adb_attempt = now + adb_backoff
                                    adb_backoff = min(24.0, adb_backoff * 2)
                                    subprocess.run(
                                        [ADB_PATH, "connect", self.adb_target], capture_output=True,
                                        text=True, timeout=2, creationflags=CREATE_NO_WINDOW,
                                    )
                    except (OSError, subprocess.SubprocessError):
                        pass
                if self.serial:
                    self.connection_type = "WI-FI (ADB)" if ":" in self.serial else "USB"
                else:
                    self.connection_type = "WI-FI" if self.imu_alive else "NONE"
                self.is_connected = self.connection_type != "NONE"

            self.root.after(0, self._update_gui_telemetry)
            time.sleep(0.4)

    def _parse_stat(self, stat_str):
        self.driver_connected = stat_str.startswith("STAT:")
        self.imu_alive = False
        self.orientation_sample = None
        self.kinect_tracking = False
        self.radar_sample = None
        fields = {}
        duplicates = set()
        if self.driver_connected:
            for item in stat_str[5:].strip().split(";"):
                key, sep, value = item.partition("=")
                if sep:
                    key = key.strip().upper()
                    if key in fields:
                        duplicates.add(key)
                    fields[key] = value.strip()

        # No age is not a zero-age sample. Older or ambiguous replies cannot
        # establish a direct IMU link, but independently detected ADB survives.
        try:
            imu_age = int(fields["IMU_AGE"])
        except (KeyError, ValueError):
            imu_age = 2000
        self.imu_alive = (fields.get("IMU_ALIVE") == "1" and 0 <= imu_age < 2000
                          and not duplicates.intersection(("IMU_ALIVE", "IMU_AGE")))
        if self.imu_alive and not duplicates.intersection(("YAW", "PITCH", "ROLL")):
            try:
                angles = tuple(float(fields[key]) for key in ("YAW", "PITCH", "ROLL"))
                if all(math.isfinite(angle) for angle in angles):
                    self.orientation_sample = (angles, time.monotonic() + (2000 - imu_age) / 1000)
            except (KeyError, ValueError):
                pass
        if not self.imu_alive and self.connection_type == "WI-FI":
            self.connection_type = "NONE"
            self.is_connected = False
        self.kinect_tracking = fields.get("KINECT") == "1"
        try:
            age = int(fields["OBS_AGE"])
            distance = float(fields["OBS"])
            if (0 <= age < 1000 and 0 <= distance <= 99
                    and not duplicates.intersection(("OBS", "OBS_AGE"))):
                self.radar_sample = (distance, time.monotonic() + (1000 - age) / 1000)
        except (KeyError, ValueError):
            # Older drivers and incomplete replies do not prove a clear radar.
            pass

        for key, attr, cast in (
            ("BATT", "batt", int), ("KMIRROR", "kinect_mirror", _flag),
            ("TILT", "kinect_tilt", int), ("SEATED", "kinect_seated", _flag),
            ("HEIGHT", "kinect_height", float), ("AUTOTILT", "kinect_auto_tilt", _flag),
            ("CAM", "cam_mode", int), ("KX", "kinect_ax", float), ("KY", "kinect_ay", float),
            ("KZ", "kinect_az", float), ("KPITCH", "kinect_pitch", float),
            ("KROLL", "kinect_roll", float), ("MLOCK", "kinect_motor_locked", _flag),
        ):
            if key in fields:
                try:
                    setattr(self, attr, cast(fields[key]))
                except ValueError:
                    pass
        phone_ip = fields.get("PHONE_IP", "")
        if phone_ip and not phone_ip.startswith("127."):
            self.phone_ip = phone_ip
        return self.driver_connected

    def _current_obstacle_distance(self):
        sample = self.radar_sample
        if self.driver_connected and sample is not None and time.monotonic() < sample[1]:
            return sample[0]
        return None

    def _orientation_labels(self):
        sample = self.orientation_sample
        if self.driver_connected and sample is not None and time.monotonic() < sample[1]:
            return tuple(f"{angle:+.1f}°" for angle in sample[0])
        return "—", "—", "—"

    def _update_gui_telemetry(self):
        if self.is_connected:
            if "USB" in getattr(self, 'connection_type', ''):
                self.lbl_phone_status.config(text=f"● ТЕЛЕФОН: USB СВЯЗЬ АКТИВНА ({self.serial})", bg="#065f46", fg="#34d399")
            else:
                self.lbl_phone_status.config(text=f"● ТЕЛЕФОН: WI-FI СВЯЗЬ АКТИВНА ({self.phone_ip})", bg="#065f46", fg="#34d399")
        else:
            if self.adb_waiting_for_auth:
                status = "Подтвердите ADB на телефоне"
            elif self.adb_wifi_host:
                status = "Автоподключение к телефону…"
            else:
                status = "Телефон: ожидание"
            self.lbl_phone_status.config(text=status, bg="#1e293b", fg="#94a3b8")

        if self.driver_connected:
            self.lbl_driver_status.config(text="● Драйвер VRFusion: отвечает", bg="#065f46", fg="#34d399")
        else:
            self.lbl_driver_status.config(text="● Драйвер VRFusion: нет ответа", bg="#1e293b", fg="#94a3b8")

        for label, value in zip((self.lbl_yaw, self.lbl_pitch, self.lbl_roll), self._orientation_labels()):
            label.config(text=value)
        if self.batt is None:
            self.lbl_batt.config(text="—", fg="#64748b")
        else:
            chg_sym = " ⚡" if getattr(self, "batt_charging", False) else ""
            b_col = "#34d399" if self.batt >= 50 else ("#fbbf24" if self.batt >= 20 else "#f87171")
            self.lbl_batt.config(text=f"{self.batt}%{chg_sym}", fg=b_col)

        if not self.driver_connected:
            self.lbl_kinect_status.config(text="Нет данных Kinect", fg="#94a3b8")
        elif self.kinect_tracking:
            self.lbl_kinect_status.config(text="Скелет отслеживается", fg="#00e676")
        else:
            self.lbl_kinect_status.config(text="Ожидание скелета...", fg="#fbbf24")

        self.lbl_tilt_val.config(text=f"{self.kinect_tilt:+d}° (Физ: {self.kinect_pitch:+.1f}°)")
        if hasattr(self, 'lbl_kinect_acc'):
            self.lbl_kinect_acc.config(text=f"X:{self.kinect_ax:+.2f}g Y:{self.kinect_ay:+.2f}g Z:{self.kinect_az:+.2f}g (Roll:{self.kinect_roll:+.1f}°)")
        self.lbl_h_val.config(text=f"{self.kinect_height:+.2f} м")
        if self.kinect_seated:
            self.btn_kinect_mode.config(text="РЕЖИМ: СИДЯ (SEATED / ВЕРХ ТЕЛА)", bg="#c026d3")
        else:
            self.btn_kinect_mode.config(text="РЕЖИМ: СТОЯ (ПОЛНЫЙ FBT)", bg="#059669")

        if self.kinect_auto_tilt:
            self.btn_auto_tilt.config(text="🎯 АВТО-ФОКУС: ВКЛ", bg="#1d4ed8", fg="#93c5fd")
        else:
            self.btn_auto_tilt.config(text="🎯 АВТО-ФОКУС: ВЫКЛ", bg="#334155", fg="#94a3b8")

        if hasattr(self, 'btn_motor_lock'):
            if self.kinect_motor_locked:
                self.btn_motor_lock.config(text="🔒 МОТОР KINECT: ЗАБЛОКИРОВАН", bg="#7f1d1d", fg="#fca5a5")
            else:
                self.btn_motor_lock.config(text="🔓 МОТОР KINECT: РАЗРЕШЁН", bg="#065f46", fg="#34d399")

        cam_names = ["ВЫКЛ", "RGB ЦВЕТ", "3D ГЛУБИНА", "IR ИК НОЧЬ", "PIP ОКНО"]
        if hasattr(self, 'btn_cam_mode') and self.cam_mode < len(cam_names):
            self.btn_cam_mode.config(text=f"📷 КАМЕРА: {cam_names[self.cam_mode]}")

        if hasattr(self, 'lbl_obs_dist'):
            d = self._current_obstacle_distance()
            if d is None:
                self.lbl_obs_dist.config(text="Радар: нет свежих данных", fg="#fbbf24")
            elif d < 0.85:
                self.lbl_obs_dist.config(text=f"⚠ ПРЕПЯТСТВИЕ РЯДОМ: {d:.2f} м", fg="#f87171")
            elif d < 99.0:
                self.lbl_obs_dist.config(text=f"Ближайший объект: {d:.2f} м", fg="#34d399")
            else:
                self.lbl_obs_dist.config(text="Радар: препятствия не обнаружены", fg="#94a3b8")

        if self.cam_preview_proc and self.cam_preview_proc.poll() is not None:
            self.cam_preview_proc = None
            self.btn_cam_preview.config(text="🪟 ОКНО КАМЕРЫ", bg="#0891b2")

    def log(self, msg):
        self.lbl_log.config(text=msg)

    def on_closing(self):
        self.polling_active = False
        if self.cam_preview_proc and self.cam_preview_proc.poll() is None:
            try:
                self.cam_preview_proc.terminate()
            except Exception:
                pass
        self.root.destroy()

if __name__ == "__main__":
    root = tk.Tk()
    app = VRFusionControlCenter(root)
    root.protocol("WM_DELETE_WINDOW", app.on_closing)
    root.mainloop()
