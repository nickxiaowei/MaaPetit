from __future__ import annotations

import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock

import release

ROOT = Path(__file__).resolve().parents[1]


class ReleaseCacheTests(unittest.TestCase):
    def test_package_requires_built_executable_even_with_old_client_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cache = root / ".build/client-cache"
            cache.mkdir(parents=True)
            (cache / "mxu.exe").write_bytes(b"MZ-cached-desktop-client")

            with mock.patch.object(release, "ROOT", root):
                with self.assertRaisesRegex(FileNotFoundError, "Build the desktop client first"):
                    release.package(root / "client/src-tauri/target/release/mxu.exe")

    def test_collect_dependency_licenses_uses_default_cargo_home_with_legacy_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            user_home = Path(tmp) / "user"
            (root / ".build/cargo").mkdir(parents=True)
            (root / "client/node_modules/.pnpm").mkdir(parents=True)
            cargo_lock = root / "client/src-tauri/Cargo.lock"
            cargo_lock.parent.mkdir()
            cargo_lock.write_text(
                '[[package]]\nname = "demo-crate"\nversion = "1.0.0"\n'
                'source = "registry+https://github.com/rust-lang/crates.io-index"\n',
                encoding="utf-8",
            )
            crate = user_home / ".cargo/registry/src/index/demo-crate-1.0.0"
            crate.mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                '[package]\nname = "demo-crate"\nversion = "1.0.0"\n', encoding="utf-8"
            )
            (crate / "LICENSE").write_text("User Cargo registry license\n", encoding="utf-8")

            output = Path(tmp) / "stage"
            with (
                mock.patch.object(release, "ROOT", root),
                mock.patch.object(Path, "home", return_value=user_home),
                mock.patch.dict(os.environ),
            ):
                os.environ.pop("CARGO_HOME", None)
                release.collect_dependency_licenses(output)

            notice = output / "licenses/dependencies/cargo/demo-crate@1.0.0/LICENSE"
            self.assertEqual(notice.read_text(encoding="utf-8"), "User Cargo registry license\n")

    def test_collect_dependency_licenses_supports_compressed_crate_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_root = Path(tmp) / "repo"
            # Fake npm pnpm store layout
            npm_pkg = fake_root / "client/node_modules/.pnpm/demo-js@1.0.0/node_modules/demo-js"
            npm_pkg.mkdir(parents=True, exist_ok=True)
            (npm_pkg / "package.json").write_text(
                json.dumps({"name": "demo-js", "version": "1.0.0", "license": "MIT"}),
                encoding="utf-8",
            )
            (npm_pkg / "LICENSE").write_text("JS MIT\n", encoding="utf-8")

            # Fake Cargo.lock
            cargo_lock = fake_root / "client/src-tauri/Cargo.lock"
            cargo_lock.parent.mkdir(parents=True, exist_ok=True)
            cargo_lock.write_text(
                '[[package]]\nname = "demo-crate"\nversion = "2.3.4"\n'
                'source = "registry+https://github.com/rust-lang/crates.io-index"\n',
                encoding="utf-8",
            )

            # Fake CARGO_HOME with ONLY registry/cache/*.crate (no registry/src, matching rust-cache)
            cargo_home = Path(tmp) / "cargo_home"
            crate_file = cargo_home / "registry/cache/index.crates.io-123/demo-crate-2.3.4.crate"
            crate_file.parent.mkdir(parents=True, exist_ok=True)
            with tarfile.open(crate_file, "w:gz") as archive:
                for rel_name, payload in (
                    ("demo-crate-2.3.4/Cargo.toml", b'[package]\nname = "demo-crate"\nversion = "2.3.4"\nlicense = "Apache-2.0"\n'),
                    ("demo-crate-2.3.4/LICENSE-APACHE", b"Apache 2.0 License\n"),
                    ("demo-crate-2.3.4/tests/LICENSE-IGNORED", b"Should be skipped\n"),
                ):
                    info = tarfile.TarInfo(name=rel_name)
                    info.size = len(payload)
                    archive.addfile(info, io.BytesIO(payload))

            output = Path(tmp) / "stage"
            output.mkdir()
            with mock.patch.object(release, "ROOT", fake_root), mock.patch.dict(
                os.environ, {"CARGO_HOME": str(cargo_home)}
            ):
                release.collect_dependency_licenses(output)

            index = json.loads((output / "licenses/dependencies/index.json").read_text(encoding="utf-8"))
            by_key = {(item["ecosystem"], item["package"]): item for item in index}
            self.assertIn(("npm", "demo-js"), by_key)
            self.assertIn(("cargo", "demo-crate"), by_key)
            self.assertEqual(by_key[("cargo", "demo-crate")]["declared_license"], "Apache-2.0")
            self.assertEqual(
                by_key[("cargo", "demo-crate")]["notices"],
                ["licenses/dependencies/cargo/demo-crate@2.3.4/LICENSE-APACHE"],
            )
            self.assertTrue((output / "licenses/dependencies/cargo/demo-crate@2.3.4/LICENSE-APACHE").is_file())
            self.assertFalse((output / "licenses/dependencies/cargo/demo-crate@2.3.4/tests/LICENSE-IGNORED").exists())


if __name__ == "__main__":
    unittest.main()
