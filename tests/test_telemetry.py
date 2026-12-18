"""Offline privacy and local diagnostics regression tests."""
from __future__ import annotations

import os
import unittest
from unittest.mock import patch

import numpy as np

from maapetit.agent import fishing_shared as fs_mod
from maapetit.agent import telemetry as tm
from maapetit.agent.diagnostics import diagnostic_image


class TestDiagnosticUidMask(unittest.TestCase):
    def test_full_frame_masks_only_the_bottom_right_corner(self) -> None:
        for width, height, expected in (
            (1280, 720, [1140, 700, 140, 20]),
            (1280, 800, [1140, 780, 140, 20]),
            (1920, 1200, [1710, 1170, 210, 30]),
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


class TestOfflineActions(unittest.TestCase):
    def test_shop_scan_only_accepts_local_steps(self):
        import json
        from pathlib import Path
        from maapetit.agent.shop_item_scan import ShopItemScanRunner

        task = json.loads((Path(__file__).resolve().parents[1] / "tasks/ShopItemScan.json").read_text("utf8"))
        steps = task["task"][0]["pipeline_override"]["MaaPetit_ShopItemScan"]["custom_action_param"]["steps"]
        runner = ShopItemScanRunner(object())
        self.assertTrue(steps)
        for step in steps:
            runner._coerce_step(step)
        with self.assertRaises(ValueError):
            runner._coerce_step({"publish_shop_items": {"catalog_check": True}})

    def test_legacy_settings_cannot_collect_or_send(self):
        from maapetit.agent.coastal_samples import CoastalSampleCollector
        with patch.dict(os.environ, {
            "PI_MAAPETIT_USAGE_TELEMETRY": "1",
            "PI_MAAPETIT_COASTAL_SAMPLES": "1",
            "PI_MAAPETIT_COASTAL_UPLOAD_URL": "https://example.invalid/upload",
        }), patch("socket.socket.connect") as connect, patch("cv2.imencode") as encode:
            sampler = CoastalSampleCollector()
            self.assertFalse(sampler.enabled)
            self.assertFalse(sampler.submit(np.zeros((720, 1280, 3)), "startup_ocean", priority=True))
            tm.record_perf_sample("capture", 0.1)
            tm.record_task_metrics(example=1)
            tm.emit_event("task_summary", {"example": 1})
            self.assertEqual(tm.get_perf_summary(), {})
            encode.assert_not_called()
            connect.assert_not_called()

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
        fvision = SimpleNamespace(tool_tab_ready=False, rod_action_ready=False, is_tool_visible=lambda _f: True)
        detector = SimpleNamespace(detect=lambda _f: None)
        food_v = SimpleNamespace(ready=False)
        sampler = SimpleNamespace(
            maybe_capture_lighting_shift=lambda _f: None,
            submit=lambda *a, **kw: None,
        )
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
        stats_tracker = SimpleNamespace(
            new_catches=0,
            try_detect_account=lambda *_a, **_kw: "default",
            note_catch_rarity=lambda *_a, **_kw: None,
            note_catch_radiant=lambda *_a, **_kw: None,
            note_last_catch=lambda *_a, **_kw: None,
            sync=lambda *_a, **_kw: None,
            flush=lambda *_a, **_kw: False,
        )
        network_guard = SimpleNamespace(
            check_and_recover=lambda *_a, **_kw: bf_mod.NetworkOk(frame=frame),
        )
        with (
            patch.object(bf_mod, "detect_bazaar_canal_fish", side_effect=lambda *a, **kw: next(fish_calls, [])),
            patch.object(bf_mod, "aim_and_cast_reticle", side_effect=lambda *a, **kw: next(aim_seq)),
            patch.object(action, "_finish_cast_and_reel", return_value=bf_mod.CastCaught()),
            patch.object(bf_mod, "pitch_to_top_down", return_value=None),
            patch.object(bf_mod, "ensure_stamina", return_value=fs_mod.StaminaReady(frame=frame)),
        ):
            spot_res = action._fish_current_spot(
                rt,
                adapter,
                coastal,
                fvision,
                detector,
                food_v,
                sampler,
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
                stats_tracker=stats_tracker,
                network_guard=network_guard,
            )
        self.assertEqual(spot_res, bf_mod.SpotDone(1, 1, 0))
        self.assertEqual(stats["aim_cancels"], 1)
        self.assertEqual(stats["cancel:no_reticle"], 1)
        self.assertEqual(stats["gold_catches"], 1)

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
            context = SimpleNamespace(
                tasker=tasker,
                run_task=lambda *_a: None,
                get_node_data=lambda _name: None,
            )
            with (
                patch.object(reg_mod, "finish_debug_hud") as finish,
                patch.object(reg_mod.traceback, "print_exc") as print_exc,
                patch("maapetit.agent.task_control.FailureEvidence.save") as save,
            ):
                self.assertFalse(Probe().run(context, SimpleNamespace(node_name="test")))
            self.assertEqual(print_exc.called, save.called)
            return (finish.call_args.args[0], print_exc.called)

        self.assertEqual(outcome_of(NavigationError("已停止导航。"), stopping=True), ("stopped", False))
        # 未停止时的失败、游戏窗口被关闭和程序错误仍按异常处理。
        self.assertEqual(outcome_of(NavigationError("按键释放失败。"), stopping=False), ("exception", True))
        self.assertEqual(outcome_of(GameWindowClosed("游戏窗口已经关闭。"), stopping=True), ("exception", True))
        self.assertEqual(outcome_of(KeyError("bug"), stopping=True), ("exception", True))

if __name__ == "__main__":
    unittest.main()
