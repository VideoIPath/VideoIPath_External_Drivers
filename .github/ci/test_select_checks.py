import unittest

from select_checks import select


def enabled(*paths, full=False):
    return {key: value for key, value in select(paths, full=full).items() if value}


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
            self.assertEqual(enabled(path), {"image": True})

    def test_rust_checks_distinguish_tests_from_shipped_code(self):
        self.assertEqual(enabled("examples/rust_example/tests/native_demo.rs"), {"rust": True})
        self.assertEqual(enabled("examples/rust_example/src/demo.rs", "examples/rust_example/README.md"),
                         {"rust": True, "image": True})
        self.assertEqual(enabled("examples/rust_example/driver-config.json"),
                         {"rust": True, "image": True, "drivers": ["examples/rust_example"]})

    def test_packager_without_driver_tests(self):
        self.assertEqual(enabled("examples/rust_example/scripts/package-driverhub.py"),
                         {"packaging": True, "image": True})

    def test_manual_and_ci_edits_run_every_suite(self):
        expected = {"all_drivers": True, "contracts": True, "rust": True, "image": True}
        self.assertEqual(enabled(full=True), expected)
        for path in (".github/workflows/ci.yml", ".github/ci/select_checks.py"):
            self.assertEqual(enabled(path), expected)
