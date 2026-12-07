"""Offline checks for clipboard-free redeem input and safe submit gating."""
from contextlib import ExitStack
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, call, patch

import numpy as np

from tests._support import ensure_runtime_stubs

ensure_runtime_stubs()

from action import claim_tasks


class RedeemInputTests(unittest.TestCase):
    def setUp(self):
        self.runtime = Mock()
        self.runtime.stopped = False
        self.runtime.click.return_value = True
        self.adapter = self.runtime._foreground_input.return_value
        self.adapter._wake_background_window.return_value = True
        self.adapter._send_window_message.return_value = True
        self.frame = np.zeros((720, 1280, 3), dtype=np.uint8)
        self.runtime.find_text.side_effect = self.find_text

    def find_text(self, _pattern, *, roi, **_kwargs):
        if roi in (claim_tasks.REDEEM_MODAL_TITLE_ROI, claim_tasks.REDEEM_RESULT_TITLE_ROI):
            return SimpleNamespace()
        return None

    def input_frame(self):
        edited = self.frame.copy()
        x, y, _, _ = claim_tasks.REDEEM_INPUT_TEXT_ROI
        edited[y + 8 : y + 24, x + 8 : x + 28] = 240
        return edited

    def run_code(self, code):
        with ExitStack() as stack:
            stack.enter_context(patch.object(claim_tasks, "Runtime", return_value=self.runtime))
            stack.enter_context(patch.object(claim_tasks, "confirmed_game_uid", return_value="123456"))
            stack.enter_context(patch.object(claim_tasks, "_load_done_redeem_codes", return_value=set()))
            stack.enter_context(patch.object(claim_tasks, "_load_bgr", return_value=None))
            stack.enter_context(patch.object(claim_tasks, "_finish_phone_subpage"))
            self.ready = stack.enter_context(patch.object(claim_tasks, "_wait_redeem_submit_ready", return_value=True))
            self.store = stack.enter_context(patch.object(claim_tasks, "_store_done_redeem_codes", return_value=True))
            self.session = stack.enter_context(patch.object(claim_tasks, "active_session")).return_value
            argv = SimpleNamespace(custom_action_param={"use_builtin": False, "codes": code})
            action = claim_tasks.RedeemCodesAction()
            return action.run.__wrapped__(action, None, argv)

    def test_verified_input_submits_and_records_under_same_account(self):
        code = "Aa星🎁"
        self.runtime.capture.side_effect = [self.frame, self.frame, self.input_frame(), self.frame]
        self.runtime.ocr.return_value = [SimpleNamespace(text="兑换成功")]

        self.assertTrue(self.run_code(code))

        units = [0x41, 0x61, 0x661F, 0xD83C, 0xDF81]
        self.assertEqual(self.adapter._send_window_message.call_args_list, [
            call(claim_tasks._WM_CHAR, unit, 1, "兑换码输入") for unit in units
        ])
        self.runtime.controller.post_input_text.assert_not_called()
        self.runtime.click_text.assert_any_call(
            "兑换", roi=claim_tasks.REDEEM_SUBMIT_ROI, post_delay=0.6, exact=True,
        )
        self.store.assert_called_once_with("123456", [code])
        self.assertNotIn(code, str(self.runtime.log.call_args_list))

    def test_caret_blink_cannot_authorize_submission(self):
        caret = self.frame.copy()
        x, y, _, _ = claim_tasks.REDEEM_INPUT_TEXT_ROI
        caret[y + 5 : y + 28, x + 10 : x + 12] = 255
        self.runtime.capture.side_effect = [self.frame, self.frame, caret]

        self.assertFalse(self.run_code("sample"))

        self.ready.assert_not_called()
        self.runtime.click_text.assert_not_called()
        self.store.assert_not_called()

    def test_cancellation_stops_mid_input_without_keeping_a_frame(self):
        self.runtime.capture.side_effect = [self.frame, self.frame]

        def cancel_after_first_message(*_args):
            self.runtime.stopped = True
            return True

        self.adapter._send_window_message.side_effect = cancel_after_first_message

        self.assertFalse(self.run_code("sample"))

        self.adapter._send_window_message.assert_called_once()
        self.session.evidence.release_frame.assert_called_once()
        self.ready.assert_not_called()
        self.runtime.click_text.assert_not_called()
        self.store.assert_not_called()
