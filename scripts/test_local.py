"""Run shared Python checks and the full frontend suite in parallel."""
from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import sys
from concurrent.futures import ThreadPoolExecutor
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
BUDGET = 20

MODULES = [
    "tests.test_agent_log_rotation",
    "tests.test_auto_recovery",
    "tests.test_config_and_window",
    "tests.test_cursor_bounds",
    "tests.test_daily_clock",
    "tests.test_debug_hud",
    "tests.test_display_profiles",
    "tests.test_docs_and_mcp",
    "tests.test_focus_lost_debounce",
    "tests.test_hdr_controller_compat",
    "tests.test_humanized_mouse_motion",
    "tests.test_i18n_integrity",
    "tests.test_mouse_guard",
    "tests.test_ort_dml",
    "tests.test_redeem_codes",
    "tests.test_task_control_coalesce",
    "tests.test_telemetry",
    "tests.test_time_budget",
]


def run(label: str, command: list[str], cwd: Path, temp: Path) -> int:
    folder = temp / label
    folder.mkdir()
    env = dict(os.environ, TEMP=str(folder), TMP=str(folder), TMPDIR=str(folder),
               MAAPETIT_LOCAL_TEST="1", OPENCV_FOR_THREADS_NUM="1", OPENBLAS_NUM_THREADS="1",
               PYTHONDONTWRITEBYTECODE="1", PYTHONUTF8="1", CI="1")
    start = perf_counter()
    result = subprocess.run(
        command, cwd=cwd, env=env, capture_output=True,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    print(f"{label}: {perf_counter() - start:.2f}s (exit {result.returncode})",
          result.stdout.decode("utf-8", "replace").rstrip(), sep="\n")
    if result.returncode and result.stderr:
        print(result.stderr.decode("utf-8", "replace"), file=sys.stderr)
    return result.returncode


def main() -> int:
    start = perf_counter()
    client = ROOT / "client"
    vitest = client / "node_modules/vitest/vitest.mjs"
    node = shutil.which("node")
    if not node or not vitest.is_file():
        raise SystemExit("Install Node and run pnpm --dir client install --frozen-lockfile first.")
    scratch = ROOT / "temp"
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch, prefix="local-tests-") as tmp:
        temp = Path(tmp).resolve()
        print(temp, flush=True)
        with ThreadPoolExecutor(max_workers=1) as pool:
            ui = pool.submit(run, "client", [
                node, str(vitest), "run", "--pool=vmThreads", "--maxWorkers=4",
            ], client, temp)
            os.chdir(ROOT)
            sys.path.insert(0, str(ROOT))
            sys.path.insert(1, str(ROOT / "src"))
            sys.path.insert(2, str(ROOT / "scripts"))
            os.environ.update(TEMP=str(temp), TMP=str(temp), TMPDIR=str(temp),
                              OPENCV_FOR_THREADS_NUM="1", OPENBLAS_NUM_THREADS="1")
            tempfile.tempdir = str(temp)
            suite = unittest.defaultTestLoader.loadTestsFromNames(MODULES)
            result = unittest.TextTestRunner(verbosity=0).run(suite)
            codes = int(not result.wasSuccessful()), ui.result()
    if temp.exists():
        raise RuntimeError(f"Cleanup failed: {temp}")
    elapsed = perf_counter() - start
    print(f"Total: {elapsed:.2f}s (budget {BUDGET}s)")
    return codes[0] or codes[1] or (2 if elapsed >= BUDGET else 0)


if __name__ == "__main__":
    sys.exit(main())
