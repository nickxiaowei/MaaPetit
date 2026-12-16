"""Reject unsafe layouts before any in-game input."""
from types import SimpleNamespace
from unittest.mock import Mock

import pytest

from maapetit.agent.action import flower_placement as action
from maapetit.agent.action.flower_placement import FlowerPlacement, PlacementError, Target, parse_targets


@pytest.mark.parametrize(("rows", "cols"), [(14, 9), (9, 14), (14, 14)])
def test_oversized_layout_stops_before_game_capture_or_input(monkeypatch, rows, cols):
    monkeypatch.setattr(action, "sys", SimpleNamespace(platform="win32"))
    rt = Mock(stopped=False)
    with pytest.raises(PlacementError, match=f"{rows}×{cols}.*13×13"):
        FlowerPlacement(rt).run(dict(mode="place", rows=rows, cols=cols, cells=["白百合"] * (rows*cols)))
    assert not rt.method_calls


def test_placement_preserves_empty_first_row_and_obstacles():
    params = dict(rows=2, cols=2, cells=[None, None, "白百合", None])
    assert parse_targets(params, ["白百合"]) == [Target("白百合", 0, 1)]
    with pytest.raises(PlacementError):
        parse_targets(params, ["红冰凌花"])
    with pytest.raises(PlacementError):
        parse_targets({**params, "rows": 3}, ["白百合"])
