import ctypes as c
import os
import subprocess
import time

from PIL import Image

from desktop import (
    A,
    SelectionPaint,
    active,
    editor,
    editor_text,
    home,
    log,
    marker_position,
    snapshot,
    start,
    text_value,
    until,
    viewer,
    writer,
    writer_controls,
    x,
    zoom_field,
    zoom_percent,
)
from live_audio import Monitor, elapsed


def selection(node):
    if A.Text.get_n_selections(node) != 1:
        return None
    span = A.Text.get_selection(node, 0)
    return span.start_offset, span.end_offset


def geometry(xid):
    values = dict(
        row.split("=", 1) for row in x("getwindowgeometry", "--shell", xid).splitlines()
    )
    return tuple(int(values[key]) for key in ("X", "Y", "WIDTH", "HEIGHT"))


def panel(size=(540, 274)):
    try:
        for xid in x(
            "search", "--onlyvisible", "--name", "^Local Shadow$"
        ).splitlines():
            box = geometry(xid)
            if box[2:] == size:
                return box
    except subprocess.CalledProcessError:
        pass
    return None


def recognize(data, box):
    image = Image.frombytes("RGB", box[2:], data, "raw", "BGRX")
    result = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "6"],
        input=b"P6\n%d %d\n255\n" % box[2:] + image.tobytes(),
        stdout=subprocess.PIPE,
        stderr=log,
        timeout=4,
        check=True,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return " ".join(result.stdout.decode().lower().split())


class Trial:
    def __init__(self, keys, microphone, record):
        self.keys = keys
        self.mic = microphone
        self.record = record
        self.box = None
        self.current = None
        self.activated = None
        self.rounds = 0
        self.root = c.c_ulong(keys.x11.XDefaultRootWindow(keys.display))
        self.voice = "Samantha"

    def read(self):
        return self.keys.rectangle(self.root, self.box)

    def begin(self):
        self.activated = time.perf_counter_ns()
        self.keys.tap()
        self.box = until(panel, bool, 5)
        painted, _ = self.wait_for(
            lambda line: "listening" in line, limit=40, voice=False
        )
        self.record("live", "activate", elapsed(self.activated, painted))
        self.rounds = 0
        self.current = self.read()

    def wait_for(self, check, limit=34, voice=True, capture=None):
        deadline = time.monotonic() + limit
        candidate = None
        observed = ""
        frames = []
        changed = None
        while time.monotonic() < deadline:
            image = self.read()
            now = time.perf_counter_ns()
            if capture:
                capture()
            if image != self.current:
                changed = now
                candidate = image
                self.current = image
                frames.append(now)
            quiet = not voice or (self.mic.last and now - self.mic.last >= 285_000_000)
            if candidate and quiet and now - changed > 95_000_000:
                observed = recognize(candidate, self.box)
                candidate = None
                if check(observed):
                    return changed, observed
                if panel() != self.box:
                    break
            time.sleep(0.005)
        raise AssertionError(
            ("visible result timed out", observed, len(frames), active())
        )

    def play(self, name):
        assert self.box and panel() == self.box
        self.mic.play(self.voice + "-" + name)

    def finish(self, name, visible, valid=True, **details):
        metrics = self.mic.stop(visible)
        self.rounds += 1
        if self.rounds == 1:
            details["activation_to_paint_ms"] = elapsed(self.activated, visible)
        self.record(
            "live",
            name,
            metrics["end_to_paint_ms"],
            valid,
            index=self.rounds,
            voice=self.voice,
            **metrics,
            **details,
        )
        assert valid
        return visible

    def command(self, name, matches, validate=lambda: True, label=None, **details):
        self.play(name)
        painted, _ = self.wait_for(matches)
        return self.finish(label or name, painted, validate(), **details)

    def stop(self, clip="stop", **details):
        self.play(clip)
        until(panel, lambda value: value is None, 6)
        ended = time.perf_counter_ns()
        self.finish("stop", ended, **details)
        self.box = None
        time.sleep(0.35)

    def writer(self, paragraph, controls, label, name, previous=False):
        attr, values = {
            "Bold": ("weight", ("400", "600")),
            "Italic": ("style", ("normal", "italic")),
            "Underline": ("underline", ("none", "single")),
        }[label]

        def style():
            return A.Text.get_attribute_run(paragraph, 1, True)[0].get(attr)

        before = snapshot(controls)
        expected = {**before, label: not before[label]}
        paint = SelectionPaint(self.keys, paragraph)
        start = time.perf_counter_ns()
        if previous:
            self.keys.hold()
            time.sleep(0.68)
        self.mic.play(self.voice + "-" + name)
        released = None
        first_attribute = None
        samples = []
        while time.perf_counter_ns() - start < 8_000_000_000:
            pixel = paint.frame()
            now = time.perf_counter_ns()
            samples.append((now, pixel))
            if previous and not released and self.mic.playback.poll() is not None:
                time.sleep(0.13)
                released = self.keys.release()
            if self.mic.last and now - self.mic.last > 40_000_000:
                if not first_attribute and style() == values[expected[label]]:
                    first_attribute = time.perf_counter_ns()
                if first_attribute and now > first_attribute + 160_000_000:
                    break
            time.sleep(0.002)
        after = paint.frame()
        assert first_attribute and after != paint.before
        assert all(digest == after for _, digest in samples[-3:])
        painted = next(at for at, digest in samples if digest == after)
        assert style() == values[expected[label]]
        assert A.Text.get_n_selections(paragraph) == 1
        assert text_value(paragraph) == "Northwind prototype"
        metrics = self.mic.stop(painted)
        self.rounds += 1
        extra = {}
        if previous:
            extra["release_to_paint_ms"] = elapsed(released, painted)
            extra["press_to_paint_ms"] = elapsed(start, painted)
        else:
            assert panel() == self.box
            if self.rounds == 1:
                extra["activation_to_paint_ms"] = elapsed(self.activated, painted)
        self.record(
            "hold" if previous else "live",
            name,
            metrics["end_to_paint_ms"],
            snapshot(controls) == expected and active().endswith("LibreOffice Writer"),
            voice=self.voice,
            index=self.rounds,
            attribute_ms=elapsed(self.mic.last, first_attribute),
            **metrics,
            **extra,
        )
        time.sleep(0.15)


def run_writer(test, count, select_text):
    writer()
    controls = writer_controls()
    document, paragraph = select_text()
    assert document
    old = bool(os.environ.get("SHADOW_PREVIOUS"))
    if not old:
        test.begin()
    for i in range(count):
        test.voice = ("Samantha", "Karen")[i % 2]
        label = ("Bold", "Italic", "Underline")[i % 3]
        test.writer(paragraph, controls, label, label.lower(), previous=old)
    if old:
        return
    assert not snapshot(controls)["Bold"]
    test.voice = "Samantha"
    test.command(
        "live-show",
        lambda s: "bold" in s and "what’s" not in s,
        validate=lambda: marker_position() is not None,
    )
    test.writer(paragraph, controls, "Bold", "live-on")
    test.voice = "Karen"
    test.writer(paragraph, controls, "Bold", "live-off")
    test.stop()


def run_motion(test, count, select_text):
    writer()
    controls = writer_controls()
    document, paragraph = select_text(select=False)
    assert document

    def selected():
        return selection(paragraph) == (0, 9)

    def unchanged():
        return text_value(paragraph) == "Northwind prototype" and (
            A.Text.get_attribute_run(paragraph, 13, True)[0].get("weight") == "400"
        )

    test.begin()
    for index in range(count):
        test.voice = ("Samantha", "Karen")[index % 2]
        test.command("live-select", lambda s: "selection updated" in s, selected)
        test.writer(paragraph, controls, "Bold", "live-make")
        assert selected() and unchanged()
        test.writer(paragraph, controls, "Bold", "live-off")
        assert selected() and unchanged()
        test.command(
            "live-clear",
            lambda s: "selection updated" in s,
            lambda: A.Text.get_n_selections(paragraph) == 0 and unchanged(),
        )
    test.stop()


def run_viewer(test, count):
    viewer()
    field = zoom_field()
    test.begin()
    for i in range(count):
        test.voice = ("Samantha", "Karen")[(i // 2) % 2]
        before = zoom_percent(field)
        direction = "out" if i % 2 else "in"
        test.play(direction)
        until(
            lambda: zoom_percent(field),
            lambda z: z < before if i % 2 else z > before,
            6,
        )
        changed = time.perf_counter_ns()
        test.finish(
            "zoom-" + direction,
            changed,
            panel() == test.box,
            endpoint="accessibility_zoom_value",
        )
        time.sleep(0.32)
    test.stop()


def approve(test, node, before, valid, name, began):
    test.play("live-approve")
    stamp = None

    def watch_edit():
        nonlocal stamp
        if not stamp and text_value(node) != before:
            stamp = time.perf_counter_ns()

    painted, _ = test.wait_for(
        lambda s: "inserted" in s or "verified" in s, limit=6, capture=watch_edit
    )
    assert stamp
    written = text_value(node)
    correct = written.startswith(before) and valid(written[len(before) :].lower())
    assert text_value(node) == written
    test.finish(
        name,
        painted,
        correct,
        end_to_text_ms=elapsed(test.mic.last, stamp),
        flow_to_verified_paint_ms=elapsed(began, painted),
    )


def run_editor(test, count):
    editor()
    node = editor_text()
    test.begin()
    for i in range(count):
        test.voice = ("Samantha", "Karen")[i % 2]
        before = text_value(node)

        def unchanged():
            return text_value(node) == before and "Mousepad" in active()

        def review(line):
            return "hello" in line and "there" in line and "insert the draft" in line

        test.command("insert", review, unchanged)
        began = test.mic.first
        if i == 0:
            for clip in ["live-ignored", "live-refuse", "live-refuseedit"]:
                time.sleep(0.30)
                test.command(clip, review, unchanged)
        time.sleep(0.30)
        approve(test, node, before, lambda t: "hello there" in t, "approve", began)
        time.sleep(0.22)
    test.voice = "Samantha"
    before = text_value(node)
    test.command("insert", review, unchanged)
    test.command("live-cancel", lambda s: "show bold" in s, unchanged)
    test.stop()
    assert text_value(node) == before


def run_draft(test, count):
    editor()
    node = editor_text()
    test.begin()
    for i in range(count):
        before = text_value(node)

        def unchanged():
            return text_value(node) == before and "Mousepad" in active()

        test.voice = ("Samantha", "Karen")[i % 2]
        test.command(
            "yesterday",
            lambda s: "cobalt" in s and "mira" in s and "insert the draft" in s,
            unchanged,
            cold=i == 0,
        )
        began = test.mic.first
        time.sleep(0.28)
        test.command(
            "first",
            lambda s: "cobalt" in s and "mira" not in s and "insert the draft" in s,
            unchanged,
        )
        time.sleep(0.30)
        approve(
            test,
            node,
            before,
            lambda t: "cobalt" in t and "mira" not in t,
            "approve-draft",
            began,
        )
        time.sleep(0.3)
    test.stop()


def run_grounded(test, count, compose=False):
    config = home / ".config/gtk-3.0"
    config.mkdir(parents=True, exist_ok=True)
    (config / "gtk.css").write_text("textview, textview text {font: 28px Sans;}")
    (config / "settings.ini").write_text("[Settings]\ngtk-cursor-blink=false\n")
    editor()
    source = "Join the Northwind review on Friday?" if compose else "Project Northwind"
    x("type", "--delay", "20", source)
    x("key", "Return")
    time.sleep(0.35)
    node = editor_text()
    before = text_value(node)
    assert before == source + "\n"
    test.begin()

    def unchanged():
        return text_value(node) == before and "Mousepad" in active()

    if compose:
        test.command(
            "live-compose",
            lambda s: "on screen" in s and ("friday" in s or "northwind" in s),
            unchanged,
        )
        test.command("live-answer", lambda s: "insert the draft" in s, unchanged)
        test.command("live-cancel", lambda s: "show bold" in s, unchanged)
        test.stop()
        assert unchanged()
        print("Check screen reply only enters a review", flush=True)
        return

    def selected():
        return selection(node) == (0, len(before))

    for index in range(count):
        test.voice = ("Samantha", "Karen")[index % 2]
        test.command(
            "live-start",
            lambda s: "selection updated" in s,
            lambda: unchanged() and A.Text.get_caret_offset(node) == 0,
        )
        test.command("live-all", lambda s: "selection updated" in s, selected)
        test.command(
            "live-end",
            lambda s: "selection updated" in s,
            lambda: unchanged()
            and A.Text.get_n_selections(node) == 0
            and A.Text.get_caret_offset(node) == len(before),
        )
        test.command(
            "live-read",
            lambda s: "on screen" in s and "northwind" in s,
            unchanged,
            label="read-editor",
            cold=index == 0,
        )
        began = test.mic.first
        test.command(
            "live-answer",
            lambda s: "insert the draft" in s and "northwind" in s,
            unchanged,
        )
        time.sleep(0.31)
        approve(
            test,
            node,
            before,
            lambda text: "northwind" in text,
            "approve-answer",
            began,
        )
        before = text_value(node)
        test.command(
            "live-select",
            lambda s: "more than one match" in s,
            lambda: unchanged() and A.Text.get_n_selections(node) == 0,
            label="ambiguous",
        )
    test.stop()


def run_canvas(test, count, case):
    start("/usr/bin/python3", "-B", "Benchmarks/ShadowControl/canvas.py")
    until(active, lambda name: name == "Preview", 8)
    time.sleep(0.55)
    assert (home / "drawn").read_text() == "blue"
    test.begin()
    if case in ("interrupt", "redirect"):
        if case == "redirect":
            test.command("live-colors", lambda s: "on screen" in s and "blue" in s)
        test.play("live-colors")
        response, _ = test.wait_for(lambda s: "reading" in s)
        test.finish("vision-start", response)
        if case == "redirect":
            (home / "next").write_text("red")
            until(lambda: (home / "drawn").read_text(), lambda c: c == "red")
            test.command(
                "live-question",
                lambda s: "on screen" in s and "red" in s and "blue" not in s,
                lambda: active() == "Preview",
                label="redirect",
            )
            time.sleep(1.6)
            observed = recognize(test.read(), test.box)
            assert (
                "on screen" in observed and "red" in observed and "blue" not in observed
            )
            print("Check spoken interruption switched to the new frame", flush=True)
            test.stop()
            return
        test.stop("live-interrupt", while_reading=True)
        time.sleep(4)
        assert panel() is None and active() == "Preview"
        return

    def pointing():
        position = marker_position()
        left, top, _, _ = geometry(x("getactivewindow"))
        return (
            position is not None
            and 220 < position[0] - left < 640
            and 450 < position[1] - top < 565
        )

    test.command("live-point", lambda s: "found in this window" in s, pointing)
    color = "blue"
    for i in range(count):
        test.voice = ("Samantha", "Karen")[i % 2]
        if case == "ocr":
            test.command(
                "live-read",
                lambda s: "on screen" in s and "northwind" in s,
                lambda: active() == "Preview",
                label="ocr-read",
                cold=i == 0,
            )
            continue
        test.play("live-colors")
        working, _ = test.wait_for(lambda s: "reading the window" in s)
        (home / "next").write_text("green")
        until(lambda: (home / "drawn").read_text(), lambda c: c == "green")
        painted, answer = test.wait_for(lambda s: "on screen" in s and color in s)
        test.finish(
            "live-colors",
            painted,
            active() == "Preview" and "green" not in answer,
            cold=i == 0,
            reading_card_ms=elapsed(test.mic.last, working),
        )
        time.sleep(0.40)
        next_color = "red" if color == "blue" else "blue"
        (home / "next").write_text(next_color)
        until(lambda: (home / "drawn").read_text(), lambda c: c == next_color)
        time.sleep(0.35)
        test.command(
            "live-change",
            lambda s: "on screen" in s
            and color in s
            and next_color in s
            and "green" not in s,
            lambda: active() == "Preview",
        )
        color = next_color
        test.command(
            "live-question",
            lambda s: "on screen" in s and color in s,
            lambda: active() == "Preview",
        )
        test.command(
            "live-read",
            lambda s: "on screen" in s and "northwind" in s,
            lambda: active() == "Preview",
        )
    if case == "canvas" and time.perf_counter_ns() - test.activated > 65_000_000_000:
        assert not any((home / "dreams").glob("*.json"))
        print("Check overnight review deferred throughout live session", flush=True)
    test.stop()


def run_guide(test, select_text):
    assert os.environ.get("SHADOW_GUIDE")
    writer()
    controls = writer_controls()
    document, paragraph = select_text(select=False)
    before = snapshot(controls)

    def unchanged():
        return (
            document
            and text_value(paragraph) == "Northwind prototype"
            and (
                A.Text.get_n_selections(paragraph) == 0 and snapshot(controls) == before
            )
        )

    test.begin()
    test.command(
        "bold",
        lambda s: "guide" in s and "bold" in s,
        lambda: unchanged() and marker_position() is not None,
        label="guide-bold",
    )
    for clip in ["insert", "live-select", "unsafe"]:
        test.command(
            clip,
            lambda s: "supported document" in s or "private" in s,
            unchanged,
            label="guide-" + clip,
        )
    test.stop()
    assert unchanged()
    print("Check guide never edited or selected", flush=True)


def run_safety(test):
    editor()
    node = editor_text()
    before = text_value(node)
    origin = x("getactivewindow")
    for reason in ["escape", "takeover", "switch"]:
        test.begin()
        test.command(
            "insert",
            lambda s: "hello" in s and "insert the draft" in s,
            lambda: text_value(node) == before,
        )
        time.sleep(0.3)
        test.play("live-approve")
        until(lambda: test.mic.last, bool)
        time.sleep(0.16)
        if reason == "escape":
            test.keys.post("Escape", "-Escape")
        elif reason == "takeover":
            x("mousemove", "--sync", "120", "180")
        else:
            start("mousepad", "--disable-server")
            until(lambda: x("getactivewindow"), lambda w: w != origin, 4)
        until(panel, lambda box: box is None, 4)
        assert test.mic.playback.wait(timeout=5) == 0
        time.sleep(0.7)
        assert text_value(node) == before and not panel()
        if reason == "switch":
            assert text_value(editor_text()) == before
        print("Check cancelled pending approval", reason, flush=True)


def run_pages(test):
    editor()
    node = editor_text()
    before = text_value(node)
    test.begin()

    def unchanged():
        return text_value(node) == before and "Mousepad" in active()

    def first(line):
        return "engineering" in line and "next page" in line

    def last(line):
        return "tomorrow" in line and "insert the draft" in line

    test.command("live-pages", first, unchanged)
    began = test.mic.first
    time.sleep(0.30)
    test.command("live-approve", first, unchanged, "unseen-refused")
    test.command("live-next", last, unchanged)
    test.command("live-previous", first, unchanged)
    test.command("live-next", last, unchanged)
    time.sleep(0.30)
    approve(
        test,
        node,
        before,
        lambda t: len(t) > 216 and "engineering" in t and "tomorrow" in t,
        "approve-pages",
        began,
    )
    test.stop()
    print("Check all pages required before approval", flush=True)


def run_excluded(test):
    editor()
    node = editor_text()
    before = text_value(node)
    test.keys.tap()
    test.box = until(lambda: panel((510, 88)), bool)
    test.wait_for(lambda s: "private" in s, voice=False, limit=2)
    assert panel() is None
    assert text_value(node) == before and "Mousepad" in active()
    print("Check excluded application refused before listening", flush=True)


def run_secret(test):
    start("/usr/bin/python3", "-B", "Benchmarks/ShadowControl/canvas.py")
    until(active, lambda name: name == "Preview", 8)
    time.sleep(0.55)
    test.begin()
    (home / "next").write_text("blocked")
    until(lambda: (home / "drawn").read_text(), lambda c: c == "blocked")
    until(panel, lambda box: box is None, 4)
    time.sleep(0.5)
    assert not panel() and active() == "Preview"
    print("Check secret appearing in window ended session", flush=True)


def run_missing(test):
    assert os.environ.get("SHADOW_NO_MODELS")
    editor()
    node = editor_text()
    before = text_value(node)
    test.keys.tap()
    test.box = until(lambda: panel((510, 88)), bool)
    test.wait_for(lambda s: "installed models" in s, voice=False, limit=2)
    assert panel() is None
    assert text_value(node) == before and "Mousepad" in active()
    assert not any((home / "models").rglob("*.gguf"))
    print("Check no listening or model fetch without installed speech", flush=True)


def exercise(app, keys, count, record, select_text, memory_snapshot):
    case = os.environ.get("SHADOW_CASE", "writer")
    with Monitor().open() as mic:
        if os.environ.get("SHADOW_MEMORY"):
            sampled = set()

            def instrumented(kind, name, *args, **kwargs):
                record(kind, name, *args, **kwargs)
                if (
                    name in ("activate", "live-colors", "yesterday", "bold", "insert")
                    and name not in sampled
                ):
                    sampled.add(name)
                    memory_snapshot(app, name)

            test = Trial(keys, mic, instrumented)
            memory_snapshot(app, "before")
        else:
            test = Trial(keys, mic, record)
        if case == "stress":
            editor()
            for i in range(count):
                test.voice = ("Samantha", "Karen")[i % 2]
                test.begin()
                test.stop()
        elif case == "safety":
            run_safety(test)
        elif case == "guide":
            run_guide(test, select_text)
        elif case == "missing":
            run_missing(test)
        elif case == "writer":
            run_writer(test, count, select_text)
        elif case == "editor":
            run_editor(test, count)
        elif case == "draft":
            run_draft(test, count)
        elif case == "viewer":
            run_viewer(test, count)
        elif case == "motion":
            run_motion(test, count, select_text)
        elif case in ("grounded", "compose"):
            run_grounded(test, count, case == "compose")
        elif case == "secret":
            run_secret(test)
        elif case == "excluded":
            run_excluded(test)
        elif case == "pages":
            run_pages(test)
        elif case in ("canvas", "interrupt", "ocr", "redirect"):
            run_canvas(test, count, case)
        else:
            raise ValueError(case)
        if os.environ.get("SHADOW_MEMORY"):
            memory_snapshot(app, "stopped")
