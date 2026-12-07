"""Game server reset clock (06:00 daily / Monday 06:00 weekly) & daily state tracking."""
from __future__ import annotations

from datetime import datetime, timedelta, timezone

from maapetit.agent.account_state import read_game_account, update_game_account

# Verified from ed.obb BRefreshPolicyCfg (slot 583):
# id=1 / 1000 REFRESH_POLICY_TYPE_DAILY = 21600s -> 06:00 local server time.
SERVER_TIMEZONE = timezone(timedelta(hours=8))
DAILY_RESET_HOUR = 6
WEEKLY_RESET_WEEKDAY = 0  # Monday
MAX_RETAINED_DAYS = 14


def server_now(now: datetime | None = None) -> datetime:
    """Normalize an instant to the server clock. Naive input is server wall time."""
    if now is None:
        return datetime.now(SERVER_TIMEZONE)
    if now.tzinfo is None:
        return now.replace(tzinfo=SERVER_TIMEZONE)
    return now.astimezone(SERVER_TIMEZONE)


def server_day_start(now: datetime | None = None) -> datetime:
    current = server_now(now)
    anchor = current.replace(hour=DAILY_RESET_HOUR, minute=0, second=0, microsecond=0)
    if current < anchor:
        anchor -= timedelta(days=1)
    return anchor


def server_day_key(now: datetime | None = None) -> str:
    """Return YYYY-MM-DD anchored to the 06:00 daily reset."""
    return server_day_start(now).strftime("%Y-%m-%d")


def next_daily_reset(now: datetime | None = None) -> datetime:
    return server_day_start(now) + timedelta(days=1)


def server_week_key(now: datetime | None = None) -> str:
    """Return ISO year-week anchored to Monday 06:00."""
    day_start = server_day_start(now)
    iso = day_start.isocalendar()
    return f"{iso.year}-W{iso.week:02d}"


def get_daily_progress(day_key: str | None = None, *, uid: str | None = None) -> dict[str, dict]:
    target_day = day_key or server_day_key()
    progress = read_game_account(uid).get("daily_progress", {})
    if not isinstance(progress, dict):
        return {}
    entry = progress.get(target_day, {})
    return dict(entry) if isinstance(entry, dict) else {}


def is_module_completed_today(module_id: str, day_key: str | None = None, *, uid: str | None = None) -> bool:
    entry = get_daily_progress(day_key, uid=uid).get(module_id)
    return isinstance(entry, dict) and entry.get("status") == "done"


def record_module_result(
    module_id: str,
    status: str,
    summary: str,
    *,
    day_key: str | None = None,
    uid: str | None = None,
) -> bool:
    target_day = day_key or server_day_key()

    def store(account):
        progress = account.get("daily_progress")
        if not isinstance(progress, dict):
            progress = {}
            account["daily_progress"] = progress
        day_map = progress.get(target_day)
        if not isinstance(day_map, dict):
            day_map = {}
            progress[target_day] = day_map
        day_map[module_id] = {
            "status": status,
            "summary": summary,
            "updated_at": server_now().isoformat(timespec="seconds"),
        }
        for stale in sorted(progress)[:-MAX_RETAINED_DAYS]:
            del progress[stale]

        # The desktop reads the active account's task record.
        account["tasks"]["petit_daily"] = {
            "period": target_day,
            "items": {
                mid: {
                    "outcome": str(rec.get("status", "")),
                    "confirmed_at": str(rec.get("updated_at", "")),
                    "summary": str(rec.get("summary", "")),
                }
                for mid, rec in day_map.items()
                if isinstance(rec, dict)
            },
        }

    return update_game_account(uid, store)
