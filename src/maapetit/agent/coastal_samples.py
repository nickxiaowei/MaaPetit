"""Local display detection and inert compatibility hooks for fishing actions."""
import ctypes
import ctypes.wintypes
import os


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


class CoastalSampleCollector:
    enabled = False

    def __init__(self, *, mode: str = "", controller: object = None) -> None:
        pass

    def submit(self, frame, event, *, meta=None, priority=None) -> bool:
        return False

    def maybe_capture_lighting_shift(self, frame) -> bool:
        return False


def submit_aim_samples(*args, **kwargs) -> None:
    pass
