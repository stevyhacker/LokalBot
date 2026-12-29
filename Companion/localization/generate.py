#!/usr/bin/env python3
"""Write the phone and tablet apps' translations from the catalogs in this folder.

    python3 Companion/localization/generate.py                     # write the Android and iOS files
    python3 Companion/localization/generate.py --check             # CI: fail when they are out of date
    python3 Companion/localization/generate.py --check --swift DIR # also compare with the texts Swift extracted

A catalog maps the English text to its translation, or to one form per plural
category. en.json holds only the entries whose English differs from the key.
DIR is the derived data of an iOS build made with SWIFT_EMIT_LOC_STRINGS=YES.
The decisions behind this are in Docs/decisions/0017-phone-and-tablet-companion-and-sync.md.
"""

import argparse
from collections import Counter
import json
from pathlib import Path
import plistlib
import re
import sys
import unicodedata
import xml.etree.ElementTree as ET
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
COMPANION = HERE.parent
ANDROID = COMPANION / "android/app/src/main/res"
IOS = COMPANION / "ios/App"
IOS_RESOURCES = IOS / "Resources"
INFO_PLIST = IOS / "Info.plist"

PLURAL_CATEGORIES = {
    "ar": "zero one two few many other",
    "es": "one many other",
    "fr": "one many other",
    "id": "other",
    "it": "one many other",
    "ja": "other",
    "ko": "other",
    "pt": "one many other",
    "ru": "one few many other",
    "sr-Latn": "one few other",
    "vi": "other",
    "zh-Hans": "other",
    "zh-Hant": "other",
}
ANDROID_FOLDERS = {
    "id": ["in"],
    "pcm": ["b+pcm"],
    "sr-Latn": ["b+sr+Latn", "sr"],
    "zh-Hans": ["b+zh+Hans"],
    "zh-Hant": ["b+zh+Hant"],
}
IOS_COPIES = {"sr-Latn": ["sr"]}
RIGHT_TO_LEFT = {"ar", "ur"}
ANDROID_KEYS = {
    "action_status_open": "status.open",
    "action_status_done": "status.done",
    "notification_channel_recording": "recording.noun",
}

PLACEHOLDER = re.compile(r"%(?:\d+\$)?(?:lld|@)|%%")
ARGUMENT = re.compile(r"%(?:(\d+)\$)?(lld|@)")
ANDROID_ARGUMENT = re.compile(r"%(?:(\d+)\$)?([sd])")
RIGHT_TO_LEFT_MARK = "\u200f"
CONTROLS = re.compile("[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\u200b\u00ad\u2060\ufeff]")
NAMES = ("LokalBot", "Tailscale", "Linux", "Face ID", "API")


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate entry: {key}")
        result[key] = value
    return result


def read_catalogs():
    catalogs = {
        path.stem: json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_pairs)
        for path in sorted(HERE.glob("*.json"))
    }
    return catalogs.pop("en"), catalogs


def starts_left_to_right(text):
    directions = [unicodedata.bidirectional(c) for c in text.replace("%lld", "").replace("%@", "A")]
    strong = [d for d in directions if d in ("L", "R", "AL")]
    return strong[:1] == ["L"] and any(d != "L" for d in strong)


def marked_right_to_left(value):
    if isinstance(value, dict):
        return {category: marked_right_to_left(text) for category, text in value.items()}
    return RIGHT_TO_LEFT_MARK + value if starts_left_to_right(re.sub(r"%\d+\$", "%", value)) else value


def forms(value):
    return value if isinstance(value, dict) else {"other": value}


def catalog_problems(english, catalogs):
    problems = []
    keys = set.union(set(english), *(set(c) for c in catalogs.values()))
    for language, catalog in catalogs.items():
        problems += [f"{language}: missing {key!r}" for key in sorted(keys - set(catalog))]
        categories = PLURAL_CATEGORIES.get(language, "one other").split()
        for key, value in catalog.items():
            source = english.get(key, key)
            if isinstance(source, dict) != isinstance(value, dict):
                problems.append(f"{language}: {key!r} is a plural in one language only")
                continue
            if isinstance(value, dict) and list(value) != categories:
                problems.append(f"{language}: {key!r} needs the plural forms {' '.join(categories)}")
            reference = forms(source)["other"]
            for text in forms(value).values():
                if not text.strip() or text != text.strip():
                    problems.append(f"{language}: empty or padded translation of {key!r}")
                if Counter(PLACEHOLDER.findall(text)) != Counter(PLACEHOLDER.findall(reference)):
                    problems.append(f"{language}: changed placeholders: {key!r} => {text!r}")
                if text.count("\n") != reference.count("\n"):
                    problems.append(f"{language}: changed line breaks: {key!r}")
                if CONTROLS.search(text):
                    problems.append(f"{language}: invisible character in the translation of {key!r}")
                problems += [f"{language}: {name} is missing: {key!r} => {text!r}" for name in NAMES if name in reference and name not in text]
    return problems


def from_android(text):
    text = re.sub(r"\\(['\"@?\\])", r"\1", text).replace("\\n", "\n")
    several = len(ANDROID_ARGUMENT.findall(text)) > 1

    def argument(match):
        position = f"{match.group(1)}$" if several else ""
        return f"%{position}{'@' if match.group(2) == 's' else 'lld'}"

    return ANDROID_ARGUMENT.sub(argument, text)


def to_android(text):
    text = ARGUMENT.sub(lambda m: f"%{m.group(1) or 1}${'s' if m.group(2) == '@' else 'd'}", text)
    text = escape(re.sub(r"(['\"\\])", r"\\\1", text).replace("\n", "\\n"))
    return re.sub(r"^([@?])", r"\\\1", text).replace(RIGHT_TO_LEFT_MARK, "\\u200f")


def android_entries():
    for element in ET.parse(ANDROID / "values/strings.xml").getroot():
        if element.get("translatable") == "false":
            continue
        name = element.get("name")
        if element.tag == "plurals":
            quantities = {item.get("quantity"): from_android(item.text) for item in element}
            yield name, quantities["other"], quantities
        else:
            text = from_android("".join(element.itertext()))
            yield name, ANDROID_KEYS.get(name, text), text


def android_files(entries, catalogs):
    for language, catalog in catalogs.items():
        lines = ['<?xml version="1.0" encoding="utf-8"?>', '<resources xmlns:tools="http://schemas.android.com/tools">']
        for name, key, _ in entries:
            value = catalog[key]
            if isinstance(value, dict):
                label = "" if ARGUMENT.search(value["other"]) else ' tools:ignore="ImpliedQuantity"'
                lines.append(f'    <plurals name="{name}"{label}>')
                lines += [f'        <item quantity="{quantity}">{to_android(text)}</item>' for quantity, text in value.items()]
                lines.append("    </plurals>")
            else:
                lines.append(f'    <string name="{name}">{to_android(value)}</string>')
        lines += ["</resources>", ""]
        for folder in ANDROID_FOLDERS.get(language, [language]):
            yield ANDROID / f"values-{folder}/strings.xml", "\n".join(lines)
    tags = "".join(f'    <locale android:name="{tag}" />\n' for tag in ["en", *catalogs])
    yield ANDROID / "xml/locales_config.xml", (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<locale-config xmlns:android="http://schemas.android.com/apk/res/android">\n'
        f"{tags}</locale-config>\n"
    )


def swift_key(key):
    return ARGUMENT.sub(lambda m: f"%{m.group(2)}", key)


def unit(text):
    return {"stringUnit": {"state": "translated", "value": text}}


def ios_localization(value):
    if not isinstance(value, dict):
        return unit(value)
    arguments = ARGUMENT.findall(value["other"])
    if not arguments:
        return unit(value["other"])
    if len(arguments) == 1:
        return {"variations": {"plural": {category: unit(text) for category, text in value.items()}}}
    plural = {category: unit(text.replace("%1$lld", "%arg")) for category, text in value.items()}
    return {
        **unit("%#@count@"),
        "substitutions": {"count": {"argNum": 1, "formatSpecifier": "lld", "variations": {"plural": plural}}},
    }


def string_catalog(entries):
    catalog = {"sourceLanguage": "en", "strings": entries, "version": "1.0"}
    return json.dumps(catalog, ensure_ascii=False, indent=2, separators=(",", " : ")).replace(RIGHT_TO_LEFT_MARK, "\\u200f") + "\n"


def ios_entry(key, english, catalogs):
    localizations = {"en": ios_localization(english)} if english != key else {}
    for language, catalog in catalogs.items():
        for code in [language, *IOS_COPIES.get(language, [])]:
            localizations[code] = ios_localization(catalog[key])
    return {"extractionState": "manual", "localizations": dict(sorted(localizations.items()))}


def permission_texts():
    info = plistlib.loads(INFO_PLIST.read_bytes())
    return {name: text for name, text in info.items() if name.endswith("UsageDescription")}


def ios_files(english, catalogs):
    permissions = permission_texts()
    keys = [key for key in next(iter(catalogs.values())) if key not in permissions.values()]
    entries = {swift_key(key): ios_entry(key, english.get(key, key), catalogs) for key in keys}
    yield IOS_RESOURCES / "Localizable.xcstrings", string_catalog(entries)
    entries = {name: ios_entry(text, {"other": text}, catalogs) for name, text in sorted(permissions.items())}
    yield IOS_RESOURCES / "InfoPlist.xcstrings", string_catalog(entries)


def swift_keys(derived_data):
    keys = set()
    files = [p for p in Path(derived_data).rglob("*.stringsdata") if any(part.startswith("LokalBotCompanion") for part in p.parts)]
    for path in files:
        for items in json.loads(path.read_text(encoding="utf-8")).get("tables", {}).values():
            keys |= {item["key"] for item in items}
    if not keys:
        raise SystemExit(f"No extracted texts under {derived_data}. Build with SWIFT_EMIT_LOC_STRINGS=YES.")
    return {key for key in keys if key not in NAMES and re.search(r"[^\W\d_]|[“”]", ARGUMENT.sub("", key))}


def usage_problems(entries, english, catalogs, derived_data):
    known = set(next(iter(catalogs.values())))
    used = {key for _, key, _ in entries} | set(permission_texts().values())
    problems = [f"No translations for the Android text {key!r}" for _, key, _ in entries if key not in known]
    problems += [f"No translations for the iOS permission text {text!r}" for text in permission_texts().values() if text not in known]
    for name, key, text in entries:
        if text != english.get(key, key):
            problems.append(f"Android's {name} reads {text!r}, but the English catalog has {english.get(key, key)!r}")
    if derived_data:
        by_swift_key = {swift_key(key): key for key in known}
        extracted = swift_keys(derived_data)
        problems += [f"No translations for the iOS text {key!r}" for key in sorted(extracted - set(by_swift_key))]
        used |= {by_swift_key[key] for key in extracted & set(by_swift_key)}
        problems += [f"Neither app uses {key!r} any more" for key in sorted(known - used)]
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--swift", metavar="DIR")
    arguments = parser.parse_args()

    english, catalogs = read_catalogs()
    entries = list(android_entries())
    problems = catalog_problems(english, catalogs) + usage_problems(entries, english, catalogs, arguments.swift)
    if problems:
        sys.exit("\n".join(problems))

    for language in RIGHT_TO_LEFT:
        catalogs[language] = {key: marked_right_to_left(value) for key, value in catalogs[language].items()}
    outputs = dict([*android_files(entries, catalogs), *ios_files(english, catalogs)])
    orphans = [p for p in ANDROID.glob("values-*/strings.xml") if p not in outputs]
    stale = [p for p, text in outputs.items() if not p.exists() or p.read_text(encoding="utf-8") != text]
    if arguments.check:
        if stale or orphans:
            names = "\n".join(str(p.relative_to(COMPANION)) for p in [*stale, *orphans])
            sys.exit(f"Out of date, run python3 Companion/localization/generate.py:\n{names}")
    else:
        for path in orphans:
            path.unlink()
        for path in stale:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(outputs[path], encoding="utf-8")
    print(f"{len(catalogs)} languages, {len(next(iter(catalogs.values())))} texts, {len(outputs)} files")


if __name__ == "__main__":
    main()
