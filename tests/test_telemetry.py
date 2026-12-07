"""Offline regression tests for lightweight PII-free structured JSON telemetry."""
from __future__ import annotations

import os
from collections import deque
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import numpy as np

from maapetit.agent import coastal_samples as cs
from maapetit.agent import telemetry as tm
from maapetit.agent.diagnostics import diagnostic_image


COASTAL_CONSENT = {"settings": {"telemetryConsentConfirmed": True, "helpImproveCoastalSamples": True}}


class TestDiagnosticUidMask(unittest.TestCase):
    def test_full_frame_masks_only_the_bottom_right_corner(self) -> None:
        for width, height, expected in (
            (1280, 720, [1140, 700, 140, 20]),
            (1280, 800, [1124, 737, 156, 63]),
            (1920, 1200, [1686, 1106, 234, 94]),
            (2560, 1080, [2350, 1050, 210, 30]),
            (1280, 5120, [1140, 5100, 140, 20]),
        ):
            with self.subTest(width=width, height=height):
                frame = np.full((height, width, 3), 255, dtype=np.uint8)
                image, box = diagnostic_image(frame)
                self.assertEqual(box, expected)
                x, y, w, h = expected
                self.assertTrue((image[y:y+h, x:x+w] == 0).all())
                self.assertEqual(np.count_nonzero(image == 0), w * h * 3)
                self.assertTrue((frame == 255).all())

    def test_small_crop_skips_uid_mask(self) -> None:
        card = np.full((80, 160, 3), 255, dtype=np.uint8)
        image, box = diagnostic_image(card, full_frame=False)
        self.assertIsNone(box)
        np.testing.assert_array_equal(image, card)


class TestStructuredTelemetry(unittest.TestCase):
    def test_structured_endpoint_and_opt_in_gates(self) -> None:
        base_env = {
            "PI_MAAPETIT_COASTAL_SAMPLES": "1",
            "PI_MAAPETIT_DEV_MODE": "0",
            "PI_MAAPETIT_TELEMETRY_URL": "https://diagnostics.maanikki.cn/maapetit-diagnostics/telemetry/events",
        }
        with patch.dict(os.environ, base_env, clear=False), patch.object(cs, "mxu_config", return_value=COASTAL_CONSENT):
            self.assertEqual(
                tm.resolve_telemetry_url(),
                "https://diagnostics.maanikki.cn/maapetit-diagnostics/telemetry/events",
            )
            self.assertTrue(tm.telemetry_enabled())
            with patch.object(cs, "mxu_config", return_value={"settings": {"helpImproveCoastalSamples": True}}):
                self.assertFalse(tm.telemetry_enabled())
            with patch.object(cs, "mxu_config", return_value={"settings": {"telemetryConsentConfirmed": True}}):
                self.assertFalse(tm.telemetry_enabled())

        with patch.dict(os.environ, {**base_env, "PI_MAAPETIT_DEV_MODE": "1"}, clear=False):
            self.assertFalse(tm.telemetry_enabled())

        with patch.dict(os.environ, {**base_env, "PI_MAAPETIT_COASTAL_SAMPLES": "0"}, clear=False):
            self.assertFalse(tm.telemetry_enabled())

    def test_legacy_screenshot_endpoint_does_not_enable_telemetry(self) -> None:
        old_env = {
            "PI_MAAPETIT_COASTAL_SAMPLES": "1",
            "PI_MAAPETIT_DEV_MODE": "0",
            "PI_MAAPETIT_COASTAL_UPLOAD_URL": "https://example.com/coastal-samples/upload",
        }
        with patch.dict(os.environ, old_env, clear=True), patch.object(cs, "mxu_config", return_value=COASTAL_CONSENT):
            self.assertEqual(tm.resolve_telemetry_url(), "")
            self.assertFalse(tm.telemetry_enabled())

    def test_sanitization_redacts_paths_and_bounds_depth(self) -> None:
        raw = {
            "action": "maapetit.coastal_fishing",
            "bad_path": r"C:\Users\alice\Desktop\secret.png",
            "unc_path": r"\\server\share\file",
            "long_path": "/home/alice/" + "x" * 120,
            "long_str": "x" * 120,
            "nan_val": float("nan"),
            "metrics": {"casts": 12, "catches": 9, "ratio": 0.751234},
        }
        clean = tm._sanitize_value(raw)
        self.assertEqual(clean["action"], "maapetit.coastal_fishing")
        self.assertEqual(clean["bad_path"], "<redacted>")
        self.assertEqual(clean["unc_path"], "<redacted>")
        self.assertEqual(clean["long_path"], "<redacted>")
        self.assertEqual(len(clean["long_str"]), 64)
        self.assertNotIn("nan_val", clean)
        self.assertEqual(clean["metrics"]["ratio"], 0.751)

    def test_sanitization_redacts_long_paths_posix_paths_and_path_objects(self) -> None:
        raw = {
            "long_win_path": r"C:\Users\very_long_username_account\AppData\Local\Programs\MaaPetit\logs\agent.log",
            "long_fwd_win_path": "D:/Users/very_long_username_account/Games/PetitPlanet/screenshots/capture.png",
            "long_unc_path": r"\\internal-fileserver\shared-folder\very_long_username\MaaPetit\config.json",
            "linux_home_path": "/home/very_long_username_account/.local/share/MaaPetit/logs/runtime.log",
            "macos_long_path": "/Users/very_long_username_account/Library/Application Support/MaaPetit/app.log",
            "tilde_path": "~/Documents/MaaPetit/very_long_private_diagnostics_archive.zip",
            "embedded_err": r"PermissionError: cannot open C:\Users\alice\AppData\Local\Temp\debug.json",
            "file_uri": "file:///home/alice/MaaPetit/config.json",
            "path_obj": Path(r"C:\Users\alice\Desktop\secret.png"),
            "rel_path_obj": Path("config/mxu-MaaPetit.json"),
            "exc_obj": RuntimeError(r"failed reading C:\Users\alice\secret.txt"),
            "safe_label": "cancel:no_reticle",
            "safe_aspect": "16:9",
            "safe_long": "a" * 80,
        }
        clean = tm._sanitize_value(raw)
        for key in (
            "long_win_path",
            "long_fwd_win_path",
            "long_unc_path",
            "linux_home_path",
            "macos_long_path",
            "tilde_path",
            "embedded_err",
            "file_uri",
            "path_obj",
            "rel_path_obj",
            "exc_obj",
        ):
            with self.subTest(key=key):
                self.assertEqual(clean[key], "<redacted>")
        self.assertEqual(clean["safe_label"], "cancel:no_reticle")
        self.assertEqual(clean["safe_aspect"], "16:9")
        self.assertEqual(clean["safe_long"], "a" * 64)

    def test_aspect_classification_and_perf_summary(self) -> None:
        self.assertEqual(tm._classify_aspect(1280, 720), "16:9")
        self.assertEqual(tm._classify_aspect(1152, 720), "16:10")
        self.assertEqual(tm._classify_aspect(1720, 720), "21:9+")
        self.assertEqual(tm._classify_aspect(960, 720), "4:3")

        with (
            patch.object(tm, "_CAPTURE_MS", deque(maxlen=64)),
            patch.object(tm, "_OCR_MS", deque(maxlen=64)),
            patch.object(tm, "_LAST_FRAME_WH", None),
        ):
            for ms in (12.0, 15.0, 18.0, 22.0, 40.0):
                tm.record_perf_sample("capture", ms, frame_wh=(1280, 720))
            tm.record_perf_sample("ocr", 85.0)
            perf = tm.get_perf_summary()
        self.assertEqual(perf["frame_wh"], [1280, 720])
        self.assertEqual(perf["aspect"], "16:9")
        self.assertEqual(perf["capture_ms_p50"], 18.0)
        self.assertEqual(perf["capture_ms_p95"], 40.0)
        self.assertEqual(perf["ocr_ms_p50"], 85.0)

    def test_telemetry_scope_and_daily_quota_env_once(self) -> None:
        with tm.telemetry_scope() as bag:
            tm.record_task_metrics(casts=5, catches=4, empty=None)
            self.assertEqual(bag, {"casts": 5, "catches": 4})

        posted: list[tuple[str, bytes]] = []

        def _fake_post(url, body, version, client_id):
            posted.append((url, body))

        class _SyncThread:
            def __init__(self, target, args=(), **_kw):
                self._target = target
                self._args = args

            def start(self):
                self._target(*self._args)

        env = {
            "PI_MAAPETIT_COASTAL_SAMPLES": "1",
            "PI_MAAPETIT_DEV_MODE": "0",
            "PI_MAAPETIT_TELEMETRY_URL": "https://diagnostics.maanikki.cn/maapetit-diagnostics/telemetry/events",
            "PI_MAAPETIT_APP_VERSION": "0.1.12",
        }
        with tempfile.TemporaryDirectory() as td:
            qpath = Path(td) / "telemetry_quota.json"
            with (
                patch.dict(os.environ, env, clear=False),
                patch.object(cs, "mxu_config", return_value=COASTAL_CONSENT),
                patch.object(tm, "_post_event", side_effect=_fake_post),
                patch.object(tm.threading, "Thread", _SyncThread),
                patch.object(tm, "_ENV_SENT_DAY", None),
                patch.object(tm, "collect_environment_metadata", return_value={"hdr": False, "gfx": {"preset": 2, "res": [1920, 1080]}}),
            ):
                self.assertTrue(tm.emit_event("task_summary", {"action": "maapetit.fishing", "outcome": "completed"}, quota_path=qpath))
                self.assertFalse(tm.emit_event("invalid_kind", {"x": 1}, quota_path=qpath))
                self.assertTrue(tm.emit_env_profile_once(quota_path=qpath))
                # Second call same day must be skipped.
                self.assertFalse(tm.emit_env_profile_once(quota_path=qpath))
            self.assertEqual(len(posted), 2)

    def test_bazaar_spot_stats_records_cancels_and_gold_without_breaking_signature(self):
        from collections import Counter
        from types import SimpleNamespace
        import numpy as np
        from maapetit.agent.action import bazaar_bridge_fishing as bf_mod
        from maapetit.agent import coastal_vision as cv_mod

        action = bf_mod.BazaarBridgeFishingAction()
        frame = np.zeros((720, 1280, 3), dtype=np.uint8)
        rt = SimpleNamespace(
            stopped=False,
            controller=object(),
            capture=lambda: frame,
            sleep=lambda _s: None,
            log=lambda *a, **kw: None,
            find_text=lambda *a, **kw: None,
            press_key=lambda *a, **kw: None,
        )
        adapter = SimpleNamespace(check=lambda: None, release=lambda: None)
        coastal = SimpleNamespace(reticle_ready=True)
        fvision = SimpleNamespace(tool_tab_ready=False, is_tool_visible=lambda _f: True)
        detector = SimpleNamespace(detect=lambda _f: None)
        food_v = SimpleNamespace(ready=False)
        fish1 = cv_mod.FishShadow(
            cx=640.0,
            cy=260.0,
            area_px=600,
            peak_contrast=24.0,
            box=(620, 240, 40, 40),
            dist_to_player=140.0,
            is_gold=False,
            source="primary",
        )
        fish2 = cv_mod.FishShadow(
            cx=520.0,
            cy=260.0,
            area_px=600,
            peak_contrast=24.0,
            box=(500, 240, 40, 40),
            dist_to_player=160.0,
            is_gold=True,
            source="gold",
        )
        aim_seq = iter([
            cv_mod.AimResult("cancelled", frame, cancel_reason="no_reticle"),
            cv_mod.AimResult("hit_cast", frame, drop_xy=(520, 260)),
        ])
        fish_calls = iter([[fish1], [fish2], []])
        stats: Counter[str] = Counter()
        with (
            patch.object(bf_mod, "detect_bazaar_canal_fish", side_effect=lambda *a, **kw: next(fish_calls, [])),
            patch.object(bf_mod, "aim_and_cast_reticle", side_effect=lambda *a, **kw: next(aim_seq)),
            patch.object(action, "_finish_cast_and_reel", return_value=("caught", 0)),
            patch.object(action, "_pitch_to_top_down", return_value=None),
            patch.object(action, "_ensure_stamina", return_value=(True, 0, frame)),
        ):
            status, c_add, cast_add, eat_add = action._fish_current_spot(
                rt,
                adapter,
                coastal,
                fvision,
                detector,
                food_v,
                side="north",
                spot_label="测试点位",
                max_catches=10,
                catches=0,
                casts=0,
                bite_timeout=10.0,
                reel_timeout=10.0,
                auto_eat=False,
                record_harvest=False,
                avoid_competition=False,
                harvest_counts=Counter(),
                stats=stats,
            )
        self.assertEqual((status, c_add, cast_add, eat_add), ("done", 1, 1, 0))
        self.assertEqual(stats["aim_cancels"], 1)
        self.assertEqual(stats["cancel:no_reticle"], 1)
        self.assertEqual(stats["gold_catches"], 1)

    def test_silent_helper_actions_never_emit_task_summary(self):
        from maapetit.agent import registration as reg_mod

        for helper_action in (
            "LogMessageAction",
            "InspectUIAction",
            "PressConfiguredKeyAction",
            "maapetit.daily_config",
            "maapetit.feature_settings",
            "maapetit.game_key",
        ):
            self.assertIn(helper_action, reg_mod._TELEMETRY_SILENT_ACTIONS)
        self.assertNotIn("maapetit.coastal_fishing", reg_mod._TELEMETRY_SILENT_ACTIONS)
        self.assertNotIn("maapetit.bazaar_bridge_fishing", reg_mod._TELEMETRY_SILENT_ACTIONS)
        self.assertNotIn("maapetit.fishing", reg_mod._TELEMETRY_SILENT_ACTIONS)

    def test_navigation_errors_after_stop_count_as_stopped(self) -> None:
        from types import SimpleNamespace

        from maapetit.agent.navigation.models import GameWindowClosed, NavigationError
        from maapetit.agent import registration as reg_mod

        def outcome_of(error: Exception, *, stopping: bool) -> tuple[str, bool]:
            token = reg_mod._LOCAL_REGISTRATION.set(True)
            try:
                @reg_mod.agent_action("test.stop_outcome")
                class Probe:
                    def run(self, _context, _argv):
                        raise error
            finally:
                reg_mod._LOCAL_REGISTRATION.reset(token)
                reg_mod._ACTION_TYPES.pop("test.stop_outcome", None)

            tasker = SimpleNamespace(stopping=stopping, controller=None)
            context = SimpleNamespace(tasker=tasker, run_task=lambda *_a: None)
            with (
                patch.object(reg_mod, "emit_event") as emit,
                patch.object(reg_mod, "emit_env_profile_once"),
                patch.object(reg_mod.traceback, "print_exc") as print_exc,
                patch("maapetit.agent.task_control.FailureEvidence.save") as save,
            ):
                self.assertFalse(Probe().run(context, SimpleNamespace(node_name="test")))
            self.assertEqual(print_exc.called, save.called)
            return (emit.call_args.args[1]["outcome"], print_exc.called)

        self.assertEqual(outcome_of(NavigationError("已停止导航。"), stopping=True), ("stopped", False))
        # 未停止时的失败、游戏窗口被关闭和程序错误仍按异常处理。
        self.assertEqual(outcome_of(NavigationError("按键释放失败。"), stopping=False), ("exception", True))
        self.assertEqual(outcome_of(GameWindowClosed("游戏窗口已经关闭。"), stopping=True), ("exception", True))
        self.assertEqual(outcome_of(KeyError("bug"), stopping=True), ("exception", True))

    def test_daily_quota_survives_app_version_changes(self) -> None:
        import datetime
        import json

        today = datetime.date.today().isoformat()
        legacy_cid = "a1b2c3d4e5f6"

        with tempfile.TemporaryDirectory() as td:
            tq_path = Path(td) / "telemetry_quota.json"

            # Legacy v0.1.12 quota files (no "version" key) already exhausted today.
            tq_path.write_text(
                json.dumps({"date": today, "count": tm.DAILY_EVENT_LIMIT, "env_sent": True, "client_id": legacy_cid}),
                encoding="utf-8",
            )

            # A new version can report its structured profile.
            cid_t = tm._reserve_telemetry_slot(is_env_profile=True, path=tq_path, version="0.1.13")
            self.assertEqual(cid_t, legacy_cid)

            # Same version on the same day keeps counting and enforces env_sent + daily cap.
            self.assertIsNone(tm._reserve_telemetry_slot(is_env_profile=True, path=tq_path, version="0.1.13"))
            for _ in range(tm.DAILY_EVENT_LIMIT - 1):
                self.assertEqual(tm._reserve_telemetry_slot(path=tq_path, version="0.1.13"), legacy_cid)
            self.assertIsNone(tm._reserve_telemetry_slot(path=tq_path, version="0.1.13"))

            self.assertEqual(tm._reserve_telemetry_slot(is_env_profile=True, path=tq_path, version="0.1.14"), legacy_cid)

            tq_saved = json.loads(tq_path.read_text(encoding="utf-8"))
            self.assertEqual((tq_saved["version"], tq_saved["count"], tq_saved["client_id"]), ("0.1.14", 1, legacy_cid))

    def test_emit_env_profile_once_reemits_after_version_bump(self) -> None:
        posted: list[str] = []

        def _fake_post(url, body, version, client_id):
            posted.append(version)

        class _SyncThread:
            def __init__(self, target, args=(), **_kw):
                self._target = target
                self._args = args

            def start(self):
                self._target(*self._args)

        base_env = {
            "PI_MAAPETIT_COASTAL_SAMPLES": "1",
            "PI_MAAPETIT_DEV_MODE": "0",
            "PI_MAAPETIT_TELEMETRY_URL": "https://diagnostics.maanikki.cn/maapetit-diagnostics/telemetry/events",
        }
        with tempfile.TemporaryDirectory() as td:
            qpath = Path(td) / "telemetry_quota.json"
            with (
                patch.object(cs, "mxu_config", return_value=COASTAL_CONSENT),
                patch.object(tm, "_post_event", side_effect=_fake_post),
                patch.object(tm.threading, "Thread", _SyncThread),
                patch.object(tm, "_ENV_SENT_DAY", None),
                patch.object(tm, "_ENV_SENT_VERSION", None),
                patch.object(tm, "collect_environment_metadata", return_value={"hdr": False}),
            ):
                with patch.dict(os.environ, {**base_env, "PI_MAAPETIT_APP_VERSION": "0.1.12"}, clear=False):
                    self.assertTrue(tm.emit_env_profile_once(quota_path=qpath))
                    self.assertFalse(tm.emit_env_profile_once(quota_path=qpath))
                with patch.dict(os.environ, {**base_env, "PI_MAAPETIT_APP_VERSION": "0.1.13"}, clear=False):
                    self.assertTrue(tm.emit_env_profile_once(quota_path=qpath))
                    self.assertFalse(tm.emit_env_profile_once(quota_path=qpath))
        self.assertEqual(posted, ["0.1.12", "0.1.13"])

    def test_uid_mask_covers_native_and_letterboxed_huds(self) -> None:
        import numpy as np
        from maapetit.agent.diagnostics import diagnostic_image

        frame = np.full((1000, 1600, 3), 255, dtype=np.uint8)
        masked, _ = diagnostic_image(frame, strict_geometry=True)
        self.assertFalse(masked[930, -1].any())
        self.assertFalse(masked[-1, -1].any())
        self.assertTrue(masked[850, -1].all())
        self.assertTrue(masked[-1, 0].all())
        with self.assertRaises(ValueError):
            diagnostic_image(frame[:, :1200], strict_geometry=True)

    def test_queued_upload_stops_after_consent_is_revoked(self) -> None:
        endpoint = "https://example.invalid/collect"
        with (
            patch.dict(os.environ, {"PI_MAAPETIT_COASTAL_SAMPLES": "1", "PI_MAAPETIT_DEV_MODE": "0"}),
            patch.object(cs, "mxu_config", return_value={"settings": {"telemetryConsentConfirmed": True}}),
            patch.object(tm.urllib.request, "urlopen") as urlopen,
        ):
            tm._post_event(endpoint, b"{}", "0.1.18", "abcdef123456")
            urlopen.assert_not_called()

    def test_catch_toast_rarity(self) -> None:
        import cv2
        import numpy as np
        from maapetit.agent import fishing_vision as fv_mod

        def _make_badge_frame(bgr: tuple[int, int, int]) -> np.ndarray:
            frame = np.full((720, 1280, 3), (40, 40, 40), dtype=np.uint8)
            cv2.circle(frame, (43, 411), 20, bgr, -1)
            return frame

        r_gold, bgr_gold = fv_mod.classify_catch_toast_rarity(_make_badge_frame((60, 166, 207)))
        r_purple, _ = fv_mod.classify_catch_toast_rarity(_make_badge_frame((165, 133, 159)))
        r_blue, _ = fv_mod.classify_catch_toast_rarity(_make_badge_frame((210, 150, 70)))
        r_green, _ = fv_mod.classify_catch_toast_rarity(_make_badge_frame((90, 175, 85)))
        r_norm, _ = fv_mod.classify_catch_toast_rarity(_make_badge_frame((198, 203, 203)))
        self.assertEqual(r_gold, "gold")
        self.assertEqual(bgr_gold, (60, 166, 207))
        self.assertEqual(r_purple, "purple")
        self.assertEqual(r_blue, "blue")
        self.assertEqual(r_green, "green")
        self.assertEqual(r_norm, "normal")


if __name__ == "__main__":
    unittest.main()
