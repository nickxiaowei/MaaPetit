"""Report the current task's point count to its local desktop host."""

import sys


def report_tree_points(count: int) -> None:
    if sys.stdout is None:
        return
    try:
        print(f"MaaPetit:tree-points={count}", flush=True)
    except (OSError, ValueError):
        # A closed output pipe must not interrupt an in-progress action.
        pass
