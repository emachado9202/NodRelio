"""Regression cases for the CI job selector."""
import unittest
from unittest.mock import patch

from ci_scope import ALL, DESKTOP, LINUX, MACS, WINDOWS, scope, select


class ScopeTests(unittest.TestCase):
    def test_components(self):
        cases = {
            "server/src/main.rs": {"server"},
            "server/Cargo.lock": {"server"},
            "Cargo.lock": DESKTOP,
            "src/net.rs": DESKTOP,
            "locales/en.json": DESKTOP,
            "assets/icon-32.png": DESKTOP,
            "src/launcher.rs": {LINUX},
            "assets/NodRelio.desktop": {LINUX},
            "assets/NodRelio.ico": {WINDOWS},
            "assets/NodRelio.icns": MACS,
            "assets/NodRelio.entitlements": MACS,
            "website/mark.svg": {"website", LINUX},
            "website/package-lock.json": {"website"},
            "docs/home.png": {"website"},
            ".github/workflows/pages.yml": {"website"},
            "scripts/check-release-source.sh": {"release_tools"},
            "package.sh": DESKTOP | {"release_tools"},
            "README.md": set(),
            "server/README.md": set(),
            "website/README.md": set(),
            "docs/releases.md": set(),
            ".github/workflows/build.yml": ALL,
            "scripts/ci_scope.py": ALL,
            "unknown": ALL,
        }
        for path, expected in cases.items():
            with self.subTest(path=path):
                self.assertEqual(scope(path), expected)

    @patch("ci_scope.subprocess.check_output")
    def test_mixed_and_empty_diffs(self, diff):
        diff.return_value = b"server/old name.rs\0website/new\nname.js\0docs/x.md\0"
        self.assertEqual(select("pull_request", "refs/pull/1/merge", "abc"), {"server", "website"})
        diff.return_value = b""
        self.assertEqual(select("push", "refs/heads/main", "abc"), set())

    def test_full_runs(self):
        self.assertEqual(select("push", "refs/tags/v1", "abc"), ALL)
        self.assertEqual(select("workflow_dispatch", "refs/heads/main", "abc"), ALL)
        self.assertEqual(select("push", "refs/heads/main", "0" * 40), ALL)


if __name__ == "__main__":
    unittest.main()
