"""CLI smoke, grammar, and repository ignore contracts; no personal data or network."""

import ast
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from support import TEMP_ROOT

ROOT = Path(__file__).resolve().parents[1]


class DeploymentTests(unittest.TestCase):
    def test_cli_help_works_without_creating_runtime_files(self):
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            home = Path(directory)
            # One interpreter loads the entry point, then asks every helper for --help.
            code = (
                "import contextlib, io, runpy, sys\n"
                "entry = runpy.run_path(sys.argv[1])\n"
                "from goodmorning.cli import COMMANDS\n"
                "import goodmorning; assert goodmorning.__file__.startswith(sys.argv[2]), goodmorning.__file__\n"
                "for helper in COMMANDS:\n"
                "    try:\n"
                '        with contextlib.redirect_stdout(io.StringIO()): code = entry["main"]([helper, "--help"])\n'
                "    except SystemExit as error: code = error.code\n"
                "    assert code in (0, None), (helper, code)\n"
                "    print(helper)\n"
            )
            result = subprocess.run(
                [
                    sys.executable,
                    "-B",
                    "-c",
                    code,
                    str(ROOT / "scripts/goodmorning.py"),
                    str(ROOT),
                ],
                cwd=home,
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            sys.path.insert(0, str(ROOT / "src"))
            from goodmorning.cli import COMMANDS

            self.assertEqual(result.stdout.split(), list(COMMANDS))
            for name in (".config", ".local", ".cache", "secretary"):
                self.assertFalse((home / name).exists())

    def test_runtime_python_sources_parse_with_supported_grammar(self):
        paths = [
            *(ROOT / "src").rglob("*.py"),
            *(ROOT / "scripts").glob("*.py"),
            *(ROOT / "integrations").rglob("*.py"),
        ]
        for path in paths:
            with self.subTest(path=path.name):
                ast.parse(path.read_text(), filename=str(path), feature_version=(3, 9))

    def test_runtime_ignore_rule_matches_only_root_secretary_directory(self):
        rules = (ROOT / ".gitignore").read_text().splitlines()
        self.assertIn("/secretary/", rules)
        self.assertNotIn("secretary/", rules)


if __name__ == "__main__":
    unittest.main()
