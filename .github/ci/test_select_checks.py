from contextlib import chdir
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from select_checks import frame_blocks, select, unchanged_frame_docs


def enabled(*paths, **options):
    return {key: value for key, value in select(paths, **options).items() if value}


class CheckSelection(unittest.TestCase):
    def test_changed_driver_only(self):
        self.assertEqual(enabled("Drivers/Blackmagic/Videohub/src/config.rs",
                                 "Drivers/Blackmagic/Videohub/tests/declared-values.json",
                                 "Drivers/Other/Meter/Dockerfile"),
                         {"drivers": ["Drivers/Blackmagic/Videohub", "Drivers/Other/Meter"]})

    def test_shared_schema_move_needs_no_rust_or_image(self):
        self.assertEqual(enabled("schemas/driver-config-v1.schema.json", "tools/driverhub_contract.py"),
                         {"contracts": True, "all_drivers": True})

    def test_docs_without_code_dependencies(self):
        self.assertEqual(enabled("Drivers/RELEASING.md", "Drivers/Vendor/Meter/README.md",
                                 "tools/README.md", "examples/rust_example/OPERATIONS.md"), {})

    def test_documented_frames_and_release_inputs(self):
        for path in ("README.md", "docs/REDUNDANT_SDP.md"):
            self.assertEqual(enabled("examples/rust_example/" + path), {"frames": True})
        for path in ("LICENSE", "examples/rust_example/deployment/DRIVERHUB.md"):
            self.assertEqual(enabled(path), {"bundle": True})

    def test_fence_matching_preserves_order_and_invalid_json(self):
        self.assertEqual(frame_blocks(b"```json\n{bad}\n```\n```json\n2\n```"), [b"{bad}\n", b"2\n"])
        self.assertEqual(frame_blocks(b"```JSON\n1\n```\n```json\r\n2\n```"), [])

    def test_pr_42_prose_only_selects_bundle(self):
        paths = ["Drivers/RELEASING.md", "examples/rust_example/OPERATIONS.md",
                 "examples/rust_example/README.md", "examples/rust_example/deployment/DRIVERHUB.md"]
        with TemporaryDirectory() as tmp, chdir(tmp):
            def git(*args):
                return subprocess.check_output(["git", "-c", "user.name=CI", "-c", "user.email=ci@invalid",
                                                "-c", "core.autocrlf=false", *args])

            git("init", "-q")
            readme = Path(paths[2])
            readme.parent.mkdir(parents=True)
            original = b"```json\n1\n```\n```json\n2\n```"
            readme.write_bytes(original)
            git("add", ".")
            git("commit", "-qm", "base")
            for content, expected in [
                (b"new prose\n" + original, {"bundle": True}),
                (original.replace(b"1", b"3"), {"bundle": True, "frames": True}),
                (b"", {"bundle": True, "frames": True}),
                (None, {"bundle": True, "frames": True}),
            ]:
                if content is None:
                    readme.unlink()
                else:
                    readme.write_bytes(content)
                git("commit", "-qam", "edit")
                unchanged = unchanged_frame_docs(paths, "HEAD~1", "HEAD")
                self.assertEqual(enabled(*paths, unchanged_frames=unchanged), expected)

    def test_runtime_changes_smoke_without_forcing_an_image_build(self):
        for name in ("compose.yaml", ".env.example"):
            self.assertEqual(enabled("examples/rust_example/" + name), {"runtime": True, "bundle": True})
        for name in ("compose.build.yaml", "scripts/check-compose.sh", "scripts/runtime-smoke.sh"):
            self.assertEqual(enabled("examples/rust_example/" + name), {"runtime": True})
        self.assertEqual(enabled("examples/rust_example/Dockerfile", "examples/rust_example/compose.yaml"),
                         {"drivers": ["examples/rust_example"], "rust": True, "image": True})

    def test_rust_checks_distinguish_tests_from_shipped_code(self):
        self.assertEqual(enabled("examples/rust_example/tests/native_demo.rs"), {"rust": True})
        self.assertEqual(enabled("examples/rust_example/src/demo.rs", "examples/rust_example/README.md"),
                         {"rust": True, "image": True})
        self.assertEqual(enabled("examples/rust_example/driver-config.json"),
                         {"runtime": True, "bundle": True, "drivers": ["examples/rust_example"]})

    def test_packager_without_driver_tests(self):
        self.assertEqual(enabled("examples/rust_example/scripts/package-driverhub.py"),
                         {"packaging": True, "image": True})

    def test_manual_and_ci_edits_run_every_suite(self):
        expected = {"all_drivers": True, "contracts": True, "rust": True, "image": True}
        self.assertEqual(enabled(full=True), expected)
        for path in (".github/workflows/ci.yml", ".github/ci/select_checks.py"):
            self.assertEqual(enabled(path), expected)
