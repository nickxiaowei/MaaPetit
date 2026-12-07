"""Offline checks for the server clock shared by daily records and the client."""
from __future__ import annotations

from datetime import datetime, timedelta, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from maapetit.agent import account_state
from maapetit.agent.daily.clock import is_module_completed_today, next_daily_reset, record_module_result, server_day_key, server_week_key
from maapetit.agent.file_io import read_json, write_json

FIRST_UID = "10000001"
SECOND_UID = "10000002"
GAME_DAY = "2026-12-07"


class TestDailyClock(unittest.TestCase):
    def test_day_key_uses_server_reset_from_any_input_timezone(self):
        before = datetime.fromisoformat("2026-12-07T05:59:00+08:00")
        after = before + timedelta(minutes=1)
        for zone in (timezone.utc, timezone(timedelta(hours=-5)), before.tzinfo):
            with self.subTest(zone=zone):
                self.assertEqual(server_day_key(before.astimezone(zone)), "2026-12-06")
                self.assertEqual(server_day_key(after.astimezone(zone)), "2026-12-07")
                self.assertEqual(next_daily_reset(before.astimezone(zone)), after)

    def test_week_key_switches_at_monday_server_reset(self):
        monday_reset = datetime.fromisoformat("2026-12-06T22:00:00+00:00")
        self.assertEqual(server_week_key(monday_reset - timedelta(minutes=1)), "2026-W49")
        self.assertEqual(server_week_key(monday_reset), "2026-W50")


class TestGameAccountHistory(unittest.TestCase):
    def setUp(self):
        folder = Path(self.enterContext(TemporaryDirectory())) / "config"
        self.legacy_path = folder / "account_state.json"
        self.account_dir = folder / "accounts"
        self.enterContext(patch.object(account_state, "STATE_PATH", self.legacy_path))
        self.enterContext(patch.object(account_state, "ACCOUNT_DIR", self.account_dir))

    def test_uid_requires_the_same_labeled_value_in_two_live_frames(self):
        ensure_runtime_stubs()

        def recognize(*text):
            runtime = SimpleNamespace(
                stopped=False,
                capture=lambda **kwargs: object(),
                sleep=lambda _: None,
                ocr=lambda **kwargs: next(hits),
            )
            hits = iter([
                [SimpleNamespace(text=part, box=(index, 0, 1, 1))
                 for index, part in enumerate(line)]
                for line in text
            ])
            return account_state.confirmed_game_uid(runtime)

        self.assertEqual(recognize(("UID：", FIRST_UID), (f"UID: {FIRST_UID}",)), FIRST_UID)
        self.assertIsNone(recognize((FIRST_UID,)))
        self.assertIsNone(recognize((f"UID: {FIRST_UID}",), (f"UID: {SECOND_UID}",)))
        self.assertIsNone(recognize((f"UID: {FIRST_UID}", "other text")))

    def test_daily_skip_ignores_unscoped_and_other_account_history(self):
        write_json(self.legacy_path, {
            "current_uid": FIRST_UID,
            "accounts": {
                "default": {"daily_progress": {GAME_DAY: {"vip_card": {"status": "done"}}}},
                FIRST_UID: {"daily_progress": {GAME_DAY: {"letter_box": {"status": "done"}}}},
            },
        })

        self.assertFalse(is_module_completed_today("vip_card", GAME_DAY))
        self.assertFalse(is_module_completed_today("letter_box", GAME_DAY))
        self.assertFalse(is_module_completed_today("vip_card", GAME_DAY, uid=FIRST_UID))
        self.assertFalse(is_module_completed_today("letter_box", GAME_DAY, uid=SECOND_UID))
        self.assertTrue(is_module_completed_today("letter_box", GAME_DAY, uid=FIRST_UID))

        self.assertFalse(record_module_result("vip_card", "done", "unconfirmed", day_key=GAME_DAY))
        self.assertFalse(self.account_dir.exists())
        self.assertTrue(record_module_result("vip_card", "done", "confirmed", day_key=GAME_DAY, uid=SECOND_UID))
        self.assertTrue(is_module_completed_today("vip_card", GAME_DAY, uid=SECOND_UID))
        self.assertFalse(is_module_completed_today("vip_card", GAME_DAY, uid=FIRST_UID))
        record = read_json(self.account_dir / "CN" / f"{SECOND_UID}.json")
        self.assertEqual(record["tasks"]["petit_daily"]["items"]["vip_card"]["outcome"], "done")
        index = read_json(self.account_dir / "index.json")
        self.assertEqual(index["active_game_account"], f"CN:{SECOND_UID}")

    def test_redeem_history_is_scoped_and_preserved_alongside_daily_state(self):
        ensure_runtime_stubs()
        from action.claim_tasks import _load_done_redeem_codes, _store_done_redeem_codes

        write_json(self.legacy_path, {"accounts": {
            "default": {"redeemed_codes": ["SHARED"]},
            FIRST_UID: {"redeemed_codes": ["OLD"]},
        }})
        self.assertEqual(_load_done_redeem_codes(None), set())
        self.assertEqual(_load_done_redeem_codes(SECOND_UID), set())
        self.assertEqual(_load_done_redeem_codes(FIRST_UID), {"OLD"})

        self.assertTrue(record_module_result("vip_card", "done", "confirmed", day_key=GAME_DAY, uid=FIRST_UID))
        self.assertTrue(_store_done_redeem_codes(FIRST_UID, ["NEW"]))
        self.assertEqual(_load_done_redeem_codes(FIRST_UID), {"OLD", "NEW"})
        self.assertEqual(_load_done_redeem_codes(SECOND_UID), set())
        self.assertTrue(is_module_completed_today("vip_card", GAME_DAY, uid=FIRST_UID))

    def test_daily_action_runs_when_only_the_shared_history_says_complete(self):
        ensure_runtime_stubs()
        from action import daily_tasks

        write_json(self.legacy_path, {"accounts": {"default": {
            "daily_progress": {GAME_DAY: {"vip_card": {"status": "done"}}},
        }}})
        runtime = SimpleNamespace(stopped=False, capture=lambda: None, log=lambda *_args, **_kw: None)
        argv = SimpleNamespace(custom_action_param={"modules": ["vip_card"], "skip_completed_today": True})
        for uid in (None, SECOND_UID):
            with (
                self.subTest(uid=uid),
                patch.object(daily_tasks, "Executors", return_value=runtime),
                patch.object(daily_tasks, "confirmed_game_uid", return_value=uid),
                patch.object(daily_tasks, "server_day_key", return_value=GAME_DAY),
                patch.dict(daily_tasks.MODULE_REGISTRY, {"vip_card": ("Vip", unittest.mock.Mock(
                    return_value=SimpleNamespace(status="done", summary="done", label="Vip")))}),
            ):
                daily_tasks.DailyRoutineAction.run.__wrapped__(daily_tasks.DailyRoutineAction(), None, argv)
                daily_tasks.MODULE_REGISTRY["vip_card"][1].assert_called_once()
