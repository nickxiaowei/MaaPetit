"""Local game-account journals and identity checks against live game captures."""
from __future__ import annotations

from contextlib import contextmanager
from datetime import datetime, timezone
import os
from pathlib import Path
import re

from maapetit.agent.file_io import read_json, write_json
from maapetit.paths import app_root

ROOT = app_root()
STATE_PATH = ROOT / "config" / "account_state.json"
ACCOUNT_DIR = ROOT / "config" / "accounts"
UID_LABEL = re.compile(r"U\s*I\s*D\s*[:：]?\s*([0-9]{6,32})", re.IGNORECASE)


def confirmed_game_uid(runtime) -> str | None:
    """Require the same labeled UID in two live captures of the HUD corner."""
    from maapetit.agent.diagnostics import image_policy
    from maapetit.agent.navigation.models import GameWindowClosed, NavigationError
    from maapetit.agent.task_control import TaskStopped

    roi = image_policy()["uid_roi"]

    def read_uid():
        if runtime.stopped:
            return None
        try:
            frame = runtime.capture(stop_on_bad_frame=False)
        except (GameWindowClosed, TaskStopped):
            raise
        except NavigationError:
            return None
        if frame is None:
            return None
        hits = sorted(runtime.ocr(roi=roi, frame=frame), key=lambda hit: hit.box[0])
        text = " ".join(hit.text.strip() for hit in hits if hit.text.strip())
        match = UID_LABEL.fullmatch(text)
        return match[1] if match else None

    uid = read_uid()
    if uid is None:
        return None
    runtime.sleep(0.1)
    return uid if read_uid() == uid else None


def _account_path(uid: str | None) -> Path | None:
    if not isinstance(uid, str) or not re.fullmatch(r"[0-9]{6,32}", uid):
        return None
    return ACCOUNT_DIR / "CN" / f"{uid}.json"


def _load_game_account(path: Path, uid: str) -> dict:
    if path.is_file():
        account = read_json(path)
        if (not isinstance(account, dict) or account.get("schema_version") != 3
                or account.get("uid") != uid or account.get("region") != "CN"
                or any(not isinstance(account.get(field), dict)
                       for field in ("tasks", "blessing", "observations"))):
            raise ValueError("游戏账号存档格式无效")
    else:
        account = {"schema_version": 3, "scope": "game_account", "region": "CN",
                   "uid": uid, "tasks": {}, "blessing": {}, "observations": {}}

    if "daily_progress" not in account or "redeemed_codes" not in account:
        legacy = read_json(STATE_PATH)
        accounts = legacy.get("accounts") if isinstance(legacy, dict) else None
        history = accounts.get(uid) if isinstance(accounts, dict) else None
        if isinstance(history, dict):
            for key, kind in (("daily_progress", dict), ("redeemed_codes", list)):
                if isinstance(history.get(key), kind):
                    account.setdefault(key, history[key])
    return account


def read_game_account(uid: str | None) -> dict:
    path = _account_path(uid)
    if path is None:
        return {}
    try:
        return _load_game_account(path, uid)
    except (OSError, ValueError):
        return {}


@contextmanager
def _journal_lock():
    ACCOUNT_DIR.mkdir(parents=True, exist_ok=True)
    with (ACCOUNT_DIR / "store.lock").open("a+b") as handle:
        handle.seek(0)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(handle.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
        # Closing the handle releases the lock, including if a write raises.
        yield


def update_game_account(uid: str | None, change=None) -> bool:
    """Publish verified account data under the same lock and schema as the client."""
    path = _account_path(uid)
    if path is None:
        return False
    try:
        with _journal_lock():
            account = _load_game_account(path, uid)
            if change is not None:
                change(account)
            if change is not None or not path.is_file():
                account["updated_at"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
                write_json(path, account)

            index_path = ACCOUNT_DIR / "index.json"
            index = read_json(index_path) if index_path.is_file() else {}
            if not isinstance(index, dict):
                return False
            key = f"CN:{uid}"
            if index.get("active_game_account") != key:
                index["active_game_account"] = key
                write_json(index_path, index)
    except (OSError, ValueError):
        return False
    return True
