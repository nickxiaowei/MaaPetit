"""Resolve writable client data independently of bundled resources."""
from __future__ import annotations

import os
from pathlib import Path


def data_directory(root: Path) -> Path:
    configured = os.environ.get("MAAPETIT_DATA_DIR")
    if configured:
        return Path(configured).expanduser()
    # Standalone MCP uses the same profile as packaged Windows desktop clients.
    if os.name == "nt" and (root / "MaaPetit.exe").is_file():
        local = Path(os.environ.get("LOCALAPPDATA", ""))
        if not local.is_absolute():
            raise RuntimeError("LOCALAPPDATA 不可用，无法定位 MaaPetit 用户数据")
        return local / "MaaPetit-Offline"
    if any(parent.suffix == ".app" for parent in root.parents):
        return Path.home()/"Library/Application Support/MXU"
    return root
