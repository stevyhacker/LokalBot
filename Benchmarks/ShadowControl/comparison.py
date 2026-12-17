import os
import re
import subprocess
import time
from pathlib import Path

import cairo
from desktop import active, editor, editor_text, home, log, start, text_value, until, x
from live import Monitor, Trial, elapsed, geometry

PAIRS = {
    "qwen3.5-2b": {"Qwen3.5-2B-Q4_K_M.gguf", "Qwen3.5-2B-mmproj-F16.gguf"},
    "qwen4-35b-a3b": {
        "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
        "mmproj-Qwen4-35B-A3B-Q8_0.gguf",
    },
}
PROJECTS = (
    "Northwind",
    "Lighthouse",
    "Evergreen",
    "Silverstone",
    "Atlas",
    "Cedar",
    "Falcon",
    "Harbor",
)
DAYS = (
    "Friday",
    "Monday",
    "Tuesday",
    "Thursday",
    "Sunday",
    "Wednesday",
    "Saturday",
    "Friday",
)
COLORS = {"blue": "1251f1", "red": "ec1d24", "green": "079637", "yellow": "ffdd00"}


DECISIONS = (
    (
        "cobalt",
        "The team chose cobalt for the onboarding icons.",
        "share a prototype",
        "Thursday",
    ),
    ("lisbon", "The workshop will take place in Lisbon.", "book the venue", "Friday"),
    ("linen", "The group approved linen for the banners.", "send samples", "Tuesday"),
    (
        "bicycle",
        "The office will offer a bicycle allowance.",
        "share the guidelines",
        "Monday",
    ),
    ("raven", "The new release is named Raven.", "publish a checklist", "Wednesday"),
    (
        "solar",
        "The council approved solar panels for the roof.",
        "ask for quotes",
        "Friday",
    ),
    (
        "mango",
        "The launch menu will include mango sorbet.",
        "update the menu",
        "Sunday",
    ),
    ("jazz", "The festival will open with jazz.", "confirm the lineup", "Thursday"),
)


def sample_notes(i):
    _, decision, action, when = DECISIONS[i]
    return f"{decision} Mira will {action} on {when}."


def loaded(pid):
    root = Path("/proc") / str(pid)
    try:
        if (root / "comm").read_text().strip() == "llama-server":
            files = {
                Path(os.fsdecode(a)).name
                for a in (root / "cmdline").read_bytes().split(b"\0")
                if a.endswith(b".gguf")
            }
            return [(pid, files)] if any("ASR" not in f for f in files) else []
        children = set()
        for task in (root / "task").glob("*/children"):
            children.update(task.read_text().split())
        return [pair for child in children for pair in loaded(child)]
    except (ProcessLookupError, FileNotFoundError):
        return []


def facts(text, expected, alternatives):
    words = re.findall("[a-z]+", text.lower())
    actual = [word for word in words if word in alternatives]
    return list(dict.fromkeys(actual)) == list(expected)


def project_name(line, project):
    compact = re.sub("[^a-z]", "", line.lower())
    return [p for p in PROJECTS if p.lower() in compact] == [project]


def reply(text, project, day):
    unsupported = (
        "here's a",
        "here is a",
        "you didn't specify",
        "you did not specify",
        "this acknowledges",
        "will get back to you",
        "will let you know",
        "i'll let you know",
        "keep you posted",
        "will confirm",
        "i'll confirm",
        "unable",
        "cannot",
        "do not have access",
        "can't",
        "not able",
        "i'll be there",
        "i'll plan to",
        "i'll attend",
        "i'm in.",
        "i'm happy to join",
        "i'd be happy to attend",
        "i would like to join",
        "i would like to attend",
        "i would love to join",
        "i would love to attend",
        "i won't",
        "count me in",
        "look forward to",
        "looking forward to",
        "i'll join",
        "i will join",
        "i can join",
        "i'd love to join",
        "i'd love to attend",
        "i'd like to join",
        "i'd like to attend",
        "will attend",
        "can attend",
        "i'm available",
        "unavailable",
        "i accept",
        "i decline",
    )
    return (
        project_name(text, project)
        and facts(text, [day.lower()], [d.lower() for d in DAYS])
        and not any(term in text.replace("’", "'") for term in unsupported)
    )


def answered(line, review):
    if review:
        return "insert the draft" in line or "check the text" in line
    return "onscreen" in line.replace(" ", "")


def has_next(line):
    return "next page" in line or bool(re.search(r"\b1\s*/\s*[2-9]\b", line))


class Comparison(Trial):
    server = None

    def ask(self, name, clip, expected, check, review=False):
        cold = self.server is None
        if cold:
            assert not loaded(self.app.pid)
        self.play(clip)
        painted, line = self.wait_for(
            lambda s: answered(s, review) or "show bold" in s, limit=65
        )
        metrics = self.mic.stop(painted)
        self.started = self.mic.first
        self.rounds += 1
        ready = answered(line, review)
        peak = None
        if ready:
            line = self.pages(line, review)
            [(pid, files)] = loaded(self.app.pid)
            assert files == PAIRS[self.expected_model], files
            assert self.server in (None, pid), "Unexpected model reload"
            self.server = pid
            status = Path(f"/proc/{pid}/status").read_text()
            peak = int(re.search(r"VmHWM:\s+(\d+) kB", status)[1])
        self.record(
            "model",
            name,
            metrics["end_to_paint_ms"],
            ready and check(line),
            voice=self.voice,
            expected=expected,
            observed=line,
            model=self.expected_model if ready else None,
            cold=cold,
            peak_rss_kib=peak,
            **metrics,
        )
        return ready

    def pages(self, line, review):
        pages = [line]
        while has_next(pages[-1]):
            assert len(pages) < 8
            time.sleep(0.36)
            self.play("live-next")
            painted, part = self.wait_for(lambda s: answered(s, review), limit=8)
            self.finish("next-page", painted)
            pages.append(part)
        return " ".join(pages)

    def insert(self, node, before, began, name, check, title="Mousepad"):
        assert text_value(node) == before
        time.sleep(0.33)
        self.play("live-approve")
        stamp = None

        def observe():
            nonlocal stamp
            if not stamp and text_value(node) != before:
                stamp = time.perf_counter_ns()

        painted, status = self.wait_for(
            lambda s: "inserted" in s or "verified" in s or "show bold" in s,
            limit=8,
            capture=observe,
        )
        written = text_value(node)
        assert written.startswith(before) and title in active()
        self.rounds += 1
        added = written[len(before) :].strip().lower()
        metrics = self.mic.stop(painted)
        self.record(
            "workflow",
            name,
            metrics["end_to_paint_ms"],
            stamp is not None
            and bool(re.search(r"\b(inserted|verified)\b", status))
            and check(added),
            voice=self.voice,
            observed=status,
            inserted=added,
            flow_ms=elapsed(began, max(painted, stamp or painted)),
            end_to_text_ms=elapsed(self.mic.last, stamp) if stamp else None,
            **metrics,
        )


def edit(test, node, name, source, clip, expected, check):
    x("key", "ctrl+a")
    x("type", "--delay", "12", source)
    x("key", "Return")
    before = until(lambda: text_value(node), lambda s: s == source + "\n")
    time.sleep(0.42)
    test.begin()
    meeting = name == "notes"
    ready = test.ask(name, clip, expected, check, review=meeting)
    began = test.started
    assert text_value(node) == before
    if ready and meeting:
        time.sleep(0.36)
        fact, _, day = expected

        def revised(s):
            return fact in s and "mira" not in s and day not in s

        ready = test.ask(
            "revise", "revise", f"{fact} without Mira or {day}", revised, review=True
        )
        check = revised
    elif ready:
        test.play("live-answer")
        painted, review = test.wait_for(lambda s: answered(s, True), limit=8)
        test.finish("live-answer", painted, text_value(node) == before)
        test.pages(review, True)
    if ready:
        test.insert(node, before, began, name, check)
    else:
        test.record("workflow", name, None, False, voice=test.voice)
    test.stop()


def mousepad(test, i):
    config = home / ".config/gtk-3.0"
    config.mkdir(parents=True, exist_ok=True)
    (config / "gtk.css").write_text("textview, textview text {font: 26px Sans;}")
    (config / "settings.ini").write_text("[Settings]\ngtk-cursor-blink=false\n")
    editor()
    if geometry(x("getactivewindow"))[2] < 1150:
        x("key", "alt+F10")
        time.sleep(0.6)
    node = editor_text()
    project = PROJECTS[i]
    day = DAYS[i]
    decision, _, _, due = DECISIONS[i]
    edit(
        test,
        node,
        "lookup",
        f"Project {project}",
        "live-read",
        project,
        lambda s: project_name(s, project),
    )
    edit(
        test,
        node,
        "reply",
        f"Join the {project} review on {day}?",
        "live-compose",
        [project, day],
        lambda s: reply(s, project, day),
    )
    edit(
        test,
        node,
        "notes",
        "Review decisions",
        "yesterday",
        [decision, "mira", due.lower()],
        lambda s: decision in s and "mira" in s and due.lower() in s,
    )


def evince(test, i):
    page = home / "Project proof.pdf"

    def render(color):
        stage = page.with_suffix(".tmp")
        surface = cairo.PDFSurface(str(stage), 700, 495)
        doc = cairo.Context(surface)
        doc.set_font_size(32)
        doc.move_to(65, 81)
        doc.show_text(f"Project {PROJECTS[i]}")
        if i >= len(COLORS):
            doc.set_font_size(19)
            doc.move_to(65, 114)
            doc.show_text("Prepared by the Willow design team")
        doc.set_source_rgb(*(v / 255 for v in bytes.fromhex(COLORS[color])))
        if i % 2:
            doc.rectangle(205, 140, 290, 290)
        else:
            doc.arc(350, 285, 145, 0, 6.29)
        doc.fill()
        doc.set_source_rgb(0.3, 0.3, 0.3)
        doc.rectangle(105, 260, 48, 48)
        doc.fill()
        doc.show_page()
        surface.finish()
        stage.replace(page)

    old = list(COLORS)[i % len(COLORS)]
    step = 1 if i < len(COLORS) else -1
    new = list(COLORS)[(i + step) % len(COLORS)]
    render(old)
    for key, value in (("show-sidebar", "false"), ("sizing-mode", "fit-page")):
        subprocess.run(
            ["gsettings", "set", "org.gnome.Evince.Default", key, value],
            stdout=log,
            stderr=log,
            check=True,
            timeout=3,
        )
    viewer = start("evince", str(page))
    try:
        until(active, lambda s: page.name in s, 12)
        xid = x("getactivewindow")
        if geometry(xid)[2] < 1350:
            x("key", "alt+F10")
        time.sleep(0.9)

        def painted(color):
            rgb = bytes.fromhex(COLORS[color])
            until(
                lambda: test.keys.rectangle(test.root, (380, 200, 680, 550)),
                lambda data: data.count(rgb[::-1]) > 10000,
                8,
            )
            time.sleep(0.5)
            assert x("getactivewindow") == xid

        painted(old)
        test.begin()
        test.ask("color", "live-colors", old, lambda s: facts(s, [old], COLORS))
        render(new)
        painted(new)
        test.ask(
            "change",
            "live-change",
            [old, new],
            lambda s: facts(s, [old, new], COLORS),
        )
        test.ask("follow-up", "live-question", new, lambda s: facts(s, [new], COLORS))
        test.ask(
            "pdf-lookup",
            "live-read",
            PROJECTS[i],
            lambda s: project_name(s, PROJECTS[i]),
        )
        assert x("getactivewindow") == xid
        test.stop()
    finally:
        viewer.terminate()
        viewer.wait(timeout=5)


def compare(app, keys, record):
    i = int(os.environ["SHADOW_VARIANT"])
    assert 0 <= i < len(PROJECTS)
    with Monitor().open() as microphone:
        test = Comparison(keys, microphone, record)
        test.app = app
        test.voice = ("Samantha", "Karen")[(i // 2) % 2]
        preference = os.environ["SHADOW_LIVE_MODEL"]
        test.expected_model = "qwen3.5-2b" if preference == "automatic" else preference
        if os.environ.get("SHADOW_MISSING_PAIR"):
            assert preference == "qwen4-35b-a3b"
            editor()
            x("type", "Project Northwind")
            node = editor_text()
            test.begin()
            test.command("live-read", lambda s: "installed models" in s)
            test.command("live-start", lambda s: "selection updated" in s)
            test.stop()
            assert text_value(node) == "Project Northwind"
            assert not loaded(app.pid) and not list((home / "models").glob("*Qwen4*"))
            print("Check missing pin refused and native controls still active")
            return
        cases = (evince, mousepad) if i % 2 else (mousepad, evince)
        for run in cases:
            run(test, i)
