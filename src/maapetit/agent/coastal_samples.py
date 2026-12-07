"""Environment metadata and consent for structured telemetry."""

from __future__ import annotations

import ctypes
import ctypes.wintypes
import datetime
import json
import os
import secrets
from pathlib import Path

from maapetit.agent.client_config import mxu_config
from maapetit.paths import app_root

ROOT = app_root()
_QUOTA_FILE = ROOT / "config" / "coastal_sample_quota.json"


def _decode_preset_flag(raw_val: int) -> tuple[int, bool]:
    """Decode miHoYo/Unity bit-30 auto-default flag (`0x40000000 | tier`)."""
    val = int(raw_val)
    if val >= 0x40000000:
        return (val & 0xFFFF, True)
    return (val, False)


def _read_game_graphics_settings() -> dict | None:
    """Read strictly non-PII PC graphics/resolution preferences from 《星布谷地》 registry."""
    if os.name != "nt":
        return None
    try:
        import winreg
    except Exception:
        return None

    out: dict = {}
    res_w: int | None = None
    res_h: int | None = None
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\miHoYo\星布谷地") as key:
            idx = 0
            while True:
                try:
                    name, val, _ = winreg.EnumValue(key, idx)
                    idx += 1
                except OSError:
                    break
                if name.startswith("GeneralLocalData_62_"):
                    raw = val.rstrip(b"\x00").decode("utf-8", "ignore") if isinstance(val, bytes) else str(val)
                    try:
                        obj = json.loads(raw)
                        if isinstance(obj, dict) and isinstance(obj.get("defaultGradeEnum"), int):
                            out["default_grade"] = int(obj["defaultGradeEnum"])
                    except Exception:
                        pass
                elif name.startswith("GeneralLocalData_22_v1_h"):
                    raw = val.rstrip(b"\x00").decode("utf-8", "ignore") if isinstance(val, bytes) else str(val)
                    try:
                        obj = json.loads(raw)
                        items = obj.get("SaveDataItems") if isinstance(obj, dict) else None
                        if isinstance(items, list):
                            gfx_items: dict[str, int | float | bool] = {}
                            for item in items:
                                if not isinstance(item, dict):
                                    continue
                                ik = item.get("key")
                                iv = item.get("value")
                                if ik == 2 and isinstance(iv, int) and not isinstance(iv, bool):
                                    tier, is_auto = _decode_preset_flag(iv)
                                    out["preset"] = tier
                                    out["preset_auto"] = is_auto
                                elif isinstance(ik, int) and 20 <= ik <= 39 and isinstance(iv, (int, float, bool)):
                                    if isinstance(iv, int) and not isinstance(iv, bool) and iv >= 0x40000000:
                                        gfx_items[str(ik)] = iv & 0xFFFF
                                    else:
                                        gfx_items[str(ik)] = iv
                            if gfx_items:
                                out["items"] = gfx_items
                    except Exception:
                        pass
                elif name.startswith("UnityGraphicsQuality_h") and isinstance(val, int):
                    out["unity_q"] = int(val)
                elif name.startswith("Screenmanager Resolution Width_h") and isinstance(val, int):
                    res_w = int(val)
                elif name.startswith("Screenmanager Resolution Height_h") and isinstance(val, int):
                    res_h = int(val)
                elif name.startswith("Screenmanager Fullscreen mode_h") and isinstance(val, int):
                    out["fs"] = int(val)
    except Exception:
        return None

    if res_w is not None and res_h is not None and res_w > 0 and res_h > 0:
        out["res"] = [res_w, res_h]
    return out or None


def _is_windows_hdr_enabled() -> bool | None:
    """Return True if any active Windows display has HDR (Advanced Color) enabled."""
    if os.name != "nt":
        return None
    try:
        wt = ctypes.wintypes
        user32 = ctypes.windll.user32
        qdc_only_active = 2
        info_get_advanced_color = 9

        class _Luid(ctypes.Structure):
            _fields_ = [("LowPart", wt.DWORD), ("HighPart", wt.LONG)]

        class _PathSource(ctypes.Structure):
            _fields_ = [
                ("adapterId", _Luid),
                ("id", wt.UINT),
                ("modeInfoIdx", wt.UINT),
                ("statusFlags", wt.UINT),
            ]

        class _Rational(ctypes.Structure):
            _fields_ = [("Numerator", wt.UINT), ("Denominator", wt.UINT)]

        class _PathTarget(ctypes.Structure):
            _fields_ = [
                ("adapterId", _Luid),
                ("id", wt.UINT),
                ("modeInfoIdx", wt.UINT),
                ("outputTechnology", wt.UINT),
                ("rotation", wt.UINT),
                ("scaling", wt.UINT),
                ("refreshRate", _Rational),
                ("scanLineOrdering", wt.UINT),
                ("targetAvailable", wt.BOOL),
                ("statusFlags", wt.UINT),
            ]

        class _PathInfo(ctypes.Structure):
            _fields_ = [("sourceInfo", _PathSource), ("targetInfo", _PathTarget), ("flags", wt.UINT)]

        class _ModeInfo(ctypes.Structure):
            _fields_ = [("infoType", wt.UINT), ("id", wt.UINT), ("adapterId", _Luid), ("pad", ctypes.c_byte * 48)]

        class _DeviceInfoHeader(ctypes.Structure):
            _fields_ = [("type", wt.UINT), ("size", wt.UINT), ("adapterId", _Luid), ("id", wt.UINT)]

        class _AdvancedColorInfo(ctypes.Structure):
            _fields_ = [
                ("header", _DeviceInfoHeader),
                ("value", wt.UINT),
                ("colorEncoding", wt.UINT),
                ("bitsPerColorChannel", wt.UINT),
            ]

        n_paths = wt.UINT(0)
        n_modes = wt.UINT(0)
        if user32.GetDisplayConfigBufferSizes(qdc_only_active, ctypes.byref(n_paths), ctypes.byref(n_modes)) != 0:
            return None
        paths = (_PathInfo * n_paths.value)()
        modes = (_ModeInfo * n_modes.value)()
        if user32.QueryDisplayConfig(qdc_only_active, ctypes.byref(n_paths), paths, ctypes.byref(n_modes), modes, None) != 0:
            return None
        for i in range(n_paths.value):
            info = _AdvancedColorInfo()
            info.header.type = info_get_advanced_color
            info.header.size = ctypes.sizeof(info)
            info.header.adapterId = paths[i].targetInfo.adapterId
            info.header.id = paths[i].targetInfo.id
            if user32.DisplayConfigGetDeviceInfo(ctypes.byref(info)) == 0 and bool(info.value & 0x2):
                return True
        return False
    except Exception:
        return None


def _read_controller_hdr_info(controller) -> tuple[bool | None, bool | None]:
    """Read `(hdr_monitor_active, hdr_tonemap)` booleans from `controller.info` if available."""
    if controller is None:
        return None, None
    try:
        info = controller.info
    except Exception:
        return None, None
    if not isinstance(info, dict):
        return None, None
    mon_hdr = info.get("hdr_monitor_active")
    tonemap = info.get("hdr_tonemap")
    return (
        mon_hdr if isinstance(mon_hdr, bool) else None,
        tonemap if isinstance(tonemap, bool) else None,
    )


def collect_environment_metadata(controller=None) -> dict:
    """Collect compact, strictly PII-free graphics & display context for sample telemetry."""
    out: dict = {}
    gfx = _read_game_graphics_settings()
    if gfx:
        out["gfx"] = gfx
    mon_hdr, tonemap = _read_controller_hdr_info(controller)
    # 优先采信 Rust HDR 代理上报的目标窗口单屏 HDR 状态（已排除副屏 HDR 与 Win11 ACM）。
    hdr = mon_hdr if mon_hdr is not None else _is_windows_hdr_enabled()
    if hdr is not None:
        out["hdr"] = hdr
    if tonemap is not None:
        out["hdr_tonemap"] = tonemap
    return out


def _current_app_version() -> str:
    return os.environ.get("PI_MAAPETIT_APP_VERSION", "").strip()[:32]


def coastal_telemetry_allowed() -> bool:
    if (os.environ.get("PI_MAAPETIT_COASTAL_SAMPLES") != "1"
            or os.environ.get("PI_MAAPETIT_DEV_MODE") == "1"):
        return False
    try:
        config = mxu_config(ROOT)
    except (OSError, ValueError):
        return False
    settings = config.get("settings") if isinstance(config, dict) else None
    return (isinstance(settings, dict)
            and settings.get("telemetryConsentConfirmed") is True
            and settings.get("helpImproveCoastalSamples") is True)


def _load_quota_state(path: Path, *, version: str | None = None) -> dict:
    today = datetime.date.today().isoformat()
    cur_ver = _current_app_version() if version is None else str(version).strip()[:32]
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            client_id = str(raw.get("client_id") or "").strip()
            if len(client_id) != 12 or any(c not in "0123456789abcdef" for c in client_id):
                client_id = secrets.token_hex(6)
            stored_ver = str(raw.get("version") or "").strip()[:32]
            if raw.get("date") == today:
                count = max(0, int(raw.get("count", 0)))
            else:
                count = 0
            return {
                "date": today,
                "version": cur_ver or stored_ver,
                "count": count,
                "client_id": client_id,
            }
    except Exception:
        pass
    return {"date": today, "version": cur_ver, "count": 0, "client_id": secrets.token_hex(6)}
