from html import unescape
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]
APP_STATE = ROOT / "LokalBot" / "AppState.swift"
SCANNED = (
    ".agents", ".claude-plugin", ".github/ISSUE_TEMPLATE", "CLI", "Companion", "Distribution", "Docs/decisions",
    "Docs/development", "Docs/guides", "LinuxWindows/README.md", "LinuxWindows/crates", "LokalBot",
    "AGENT_SETUP.md", "PRIVACY.md", "README*.md", "SECURITY.md", "SUPPORT.md",
    "Website",
)
SUFFIXES = {".md", ".swift", ".rs", ".ts", ".tsx", ".json", ".yml", ".kt", ".py", ".html", ".txt", ".xml"}
WEB_SUFFIXES = {".py", ".html", ".txt", ".xml"}
GENERATED = {"LinuxWindows/crates/lokalbot-i18n/src/catalogs.rs"}
OTHER_APPS = {"Settings › Recording"}
SEPARATOR = r"[\s\\\"+]*(?:→|›|▸|->|>)[\s\\\"+*]*"


def former_names(source):
    body = source.split("var formerNames: [String]", 1)[1].split("default: []", 1)[0]
    return re.findall(r'"([^"]+)"', body)


def page_names(source):
    body = source.split("var displayName: String", 1)[1].split("var formerNames", 1)[0]
    return re.findall(r'case \.\w+: "([^"]+)"', body)


def web_text(source):
    decoded = unescape(unescape(source))
    return re.sub(r"</?[a-z][^<>]*>", lambda tag: "\n" * tag.group().count("\n"), decoded, flags=re.IGNORECASE)


def stale_paths(text, names):
    listed = "|".join(re.escape(name).replace(r"\ ", r"[\s\\]+") for name in names)
    pattern = re.compile(rf"(?<!System )Settings{SEPARATOR}(?:{listed})(?![\w&]|\s+&)", re.IGNORECASE)
    return [(text.count("\n", 0, match.start()) + 1, " ".join(match.group().split())) for match in pattern.finditer(text)]


class SettingsNamesTests(unittest.TestCase):
    def setUp(self):
        self.source = APP_STATE.read_text(encoding="utf-8")
        self.names = former_names(self.source)

    def test_the_names_come_from_the_settings_pages(self):
        self.assertIn("External Agents", self.names)
        self.assertIn("AI agents", page_names(self.source))
        self.assertFalse(set(self.names) & set(page_names(self.source)))

    def test_former_names_are_found_across_line_breaks_and_markup(self):
        for text in ("Settings → External Agents", "**Settings → External\nAgents**", "Settings > Day Memory",
                     'Settings → \\\n    Personal Context', '"Settings → " + "Advanced"'):
            self.assertTrue(stale_paths(text, self.names), text)
        for text in ("System Settings → Privacy & Security", "Settings → AI agents", "Settings → Privacy & permissions",
                     "Personal Context"):
            self.assertFalse(stale_paths(text, self.names), text)

    def test_former_names_are_found_in_web_pages(self):
        for text in ("<strong>Settings &gt; External Agents</strong>", "Settings &rarr; Privacy &amp; Data",
                     "<strong>Settings > Day Memory > Daily note export</strong>", "Settings → <strong>Writing</strong>",
                     "&lt;strong&gt;Settings &amp;gt; Advanced&lt;/strong&gt;"):
            self.assertTrue(stale_paths(web_text(text), self.names), text)
        for text in ("<strong>Settings &gt; AI agents</strong>", "Settings &gt; Privacy &amp; permissions",
                     "Settings &gt; Models &gt; Advanced"):
            self.assertFalse(stale_paths(web_text(text), self.names), text)
        self.assertEqual(stale_paths(web_text("<p\nclass='a'>\nSettings &gt; Writing</p>"), self.names)[0][0], 3)

    def test_nothing_sends_people_or_agents_to_a_renamed_settings_page(self):
        listed = subprocess.run(["git", "ls-files", "-co", "--exclude-standard", "--", *SCANNED], cwd=ROOT,
                                check=True, capture_output=True, text=True).stdout.splitlines()
        self.assertGreater(len(listed), 100)
        found = []
        for name in listed:
            path = ROOT / name
            if path.suffix not in SUFFIXES or name in GENERATED or not path.is_file():
                continue
            source = path.read_text(encoding="utf-8", errors="replace")
            if path.suffix in WEB_SUFFIXES:
                source = web_text(source)
            for line, text in stale_paths(source, self.names):
                if text not in OTHER_APPS:
                    found.append(f"{name}:{line}: {text}")
        self.assertEqual(found, [], "use the page's current name from SettingsTab.displayName")


if __name__ == "__main__":
    unittest.main()
