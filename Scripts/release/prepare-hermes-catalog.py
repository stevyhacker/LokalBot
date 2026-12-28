import argparse
import json
from pathlib import Path
import re
import subprocess

try:
    from ruamel.yaml import YAML
    load_yaml = YAML(typ="safe").load
except ImportError:
    from yaml import safe_load as load_yaml


ROOT = Path(__file__).resolve().parents[2]
PACKAGE = "Distribution/hermes-plugin"
REPOSITORY = "https://github.com/stevyhacker/LokalBot"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True, stderr=subprocess.DEVNULL).strip()


def entry(pin, platforms):
    if not re.fullmatch("[0-9a-f]{40}", pin) or git("cat-file", "-t", pin) != "commit":
        raise ValueError("Expected a full lowercase Git commit SHA.")
    prefix = f"{pin}:{PACKAGE}/"
    for path in ("__init__.py", "bridge.py", "demo.py", "README.md", "skills/recall/SKILL.md"):
        if git("cat-file", "-t", prefix + path) != "blob":
            raise ValueError(f"Missing {path} at this pin.")
    manifest = load_yaml(git("show", prefix + "plugin.yaml"))
    if manifest["name"] != "lokalbot" or not manifest["provides_tools"]:
        raise ValueError("Check the plugin ID and generated tool list.")
    capabilities = {key: manifest.get(key, []) for key in
                    ("provides_tools", "provides_hooks", "provides_middleware", "requires_env")}
    if any(capabilities[key] for key in ("provides_hooks", "provides_middleware", "requires_env")):
        raise ValueError("Update the disclosure for new capabilities before preparing a listing.")
    return {
        "name": manifest["name"], "title": "LokalBot · Search meeting decisions in Hermes",
        "repo": REPOSITORY, "subdir": PACKAGE, "sha": pin,
        "version": str(manifest["version"]), "requires_hermes": manifest["requires_hermes"],
        "description": manifest["description"], "maintainer": "stevyhacker", "tier": "community",
        "category": "tools", "platforms": sorted(set(platforms)), "readme": True,
        "docs_url": "https://www.lokalbot.com/hermes?utm_source=hermes&utm_medium=plugin&utm_campaign=meeting_recall&utm_content=catalog",
        "capabilities": capabilities,
    }


def main():
    parser = argparse.ArgumentParser(description="Prepare local review files without submitting anything.")
    parser.add_argument("commit")
    parser.add_argument("--tested-platform", action="append", required=True, choices=["linux", "macos", "windows"])
    args = parser.parse_args()
    try:
        data = entry(args.commit, args.tested_platform)
    except (KeyError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(f"Cannot read a complete LokalBot plugin at this commit. {error}")
    out = ROOT / "Local/hermes"
    catalog = out / "plugin-catalog"
    catalog.mkdir(parents=True, exist_ok=True)
    (catalog / "lokalbot.yaml").write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    body = f"""## LokalBot {data['version']}

Add [the plugin source]({REPOSITORY}/tree/{args.commit}/{PACKAGE}) as a community tool.
The Python SDK registers {', '.join(data['capabilities']['provides_tools'])},
the /lokalbot preview and setup command, and the recall skill.
Tested platforms: {', '.join(data['platforms'])}.

## Disclosures

The plugin locates and checks the installed native helper outside the plugin folder.
Each live read starts lokalbot-cli directly with search, get or actions, without a shell.
Queries can appear in process listings. The external-agent meeting grant covers the whole library.
Hermes can store returned snippets, summaries, commitments and source metadata and send them
to the selected model provider. No plugin network calls, telemetry, credentials, bundled executables,
self-updates, global hooks or background jobs.

## Verification

- [ ] Confirm the public pin, owner, supported platforms and setup guide.
- [ ] Run manifest --check and plugins validate --require-sdk --install-deps at this pin.
- [ ] Check a clean install, sample retrieval, revocation and removal. Attach results.
"""
    (out / "pr-body.md").write_text(body, encoding="utf-8")
    print(f"Prepared {catalog / 'lokalbot.yaml'} and {out / 'pr-body.md'}")


if __name__ == "__main__":
    main()
