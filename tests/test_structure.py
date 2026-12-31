"""Source layout and CLI migration contracts; no personal data or network."""

import ast
import io
import subprocess
import sys
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
import tempfile

from support import TEMP_ROOT

from goodmorning.cli import COMMANDS, main
from goodmorning.paths import ROOT as PUBLIC_ROOT
from goodmorning.paths import WEB_ASSETS
from goodmorning.web.briefing_resources import ICON_TYPES
from goodmorning.web.briefing_server import BrowserApp


class StructureTests(unittest.TestCase):
    def test_only_one_public_command_entry_point_remains(self):
        # Exact: removed helpers (install_skill.py, package_release.py, projects.mjs) stay gone.
        self.assertEqual(
            {p.name for p in (ROOT / "scripts").iterdir() if p.is_file()},
            {"goodmorning.py"},
        )
        self.assertEqual(PUBLIC_ROOT, ROOT)
        self.assertTrue((WEB_ASSETS / "maintenance.html").is_file())
        self.assertFalse((WEB_ASSETS / "edition.html").exists())

    def test_page_icons_work_for_rune_shell_and_auth_pages(self):
        from goodmorning.web import rune_app

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as directory:
            root = Path(directory)
            (root / "profile.md").write_text("timezone: UTC\n")
            app = BrowserApp(root)
            for route in ("/gm", "/gn", "/schedule", "/letters", "/chat", "/about-me"):
                shell = rune_app.render_shell(
                    app.csrf,
                    "en",
                    default_route=route,
                    asset_urls=app.resources.urls,
                )
                self.assertIn(b"/icons/app-32.png", shell)
                self.assertNotIn(b'href="icons/', shell)
            self.assertEqual(set(ICON_TYPES), {"icons/app-32.png", "icons/app-192.png"})

    def test_source_imports_do_not_depend_on_old_top_level_modules(self):
        legacy = {p.stem for p in (ROOT / "src/goodmorning").rglob("*.py")}
        for path in (ROOT / "src/goodmorning").rglob("*.py"):
            for node in ast.walk(ast.parse(path.read_text())):
                if isinstance(node, ast.ImportFrom) and not node.level:
                    self.assertNotIn(
                        (node.module or "").split(".")[0], legacy, str(path)
                    )
                elif isinstance(node, ast.Import):
                    for name in node.names:
                        self.assertNotIn(name.name.split(".")[0], legacy, str(path))

    def test_invalid_command_stops_before_any_helper(self):
        original = sys.argv
        with (
            patch("goodmorning.cli.import_module") as helper,
            redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit) as raised,
        ):
            main(["missing"])
        self.assertEqual(raised.exception.code, 2)
        helper.assert_not_called()
        self.assertIs(sys.argv, original)

    def test_help_is_lazy_and_needs_no_optional_rendering_dependencies(self):
        code = (
            "import sys; sys.path.insert(0, sys.argv[1]); "
            "from goodmorning.cli import main; "
            '\ntry: main(["--help"])\nexcept SystemExit: pass\n'
            'assert "markdown" not in sys.modules; assert "PIL" not in sys.modules'
        )
        result = subprocess.run(
            [sys.executable, "-B", "-c", code, str(ROOT / "src")],
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        for command in COMMANDS:
            self.assertIn(command, result.stdout)

    def test_removed_image_plugin_is_not_referenced_by_active_instructions(self):
        self.assertFalse((ROOT / "plugins/briefing-delivery").is_dir())
        for path in [
            ROOT / "README.md",
            ROOT / "AGENTS.md",
            ROOT / ".opencode/agents/secretary.md",
            *list((ROOT / "docs").glob("*.md")),
        ]:
            for obsolete in (
                "briefing_cards",
                "plugins/briefing-delivery",
                "docs/image-delivery.md",
            ):
                self.assertNotIn(obsolete, path.read_text(), str(path))

    def test_doc_links_resolve_to_existing_files(self):
        import re

        pattern = re.compile(r"`(docs/[A-Za-z0-9_./-]+\.md)`")
        files = [
            ROOT / "AGENTS.md",
            ROOT / ".opencode/agents/secretary.md",
            *sorted((ROOT / "docs").glob("*.md")),
        ]
        for path in files:
            for ref in pattern.findall(path.read_text()):
                self.assertTrue(
                    (ROOT / ref).is_file(),
                    f"Broken doc link `{ref}` in {path.relative_to(ROOT)}",
                )
        for readme in (ROOT / "README.md", ROOT / "README.zh-CN.md"):
            if not readme.is_file():
                continue
            for ref in re.findall(
                r"\((docs/[A-Za-z0-9_./-]+\.md)\)", readme.read_text()
            ):
                self.assertTrue(
                    (ROOT / ref).is_file(),
                    f"Broken doc link `{ref}` in {readme.name}",
                )

    def test_secretary_agent_denies_execute_tool(self):
        text = (ROOT / ".opencode/agents/secretary.md").read_text()
        self.assertIn('- action: execute\n    resource: "*"\n    effect: deny', text)
