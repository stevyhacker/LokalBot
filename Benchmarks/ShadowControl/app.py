import hashlib
import json
import os
import random
import subprocess
import time

from desktop import (
    A,
    Keys,
    SelectionPaint,
    active,
    active_frame,
    tree,
    binary,
    editor,
    editor_text,
    home,
    init,
    log,
    ms,
    observe,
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
from virtual_audio import speak, virtual_audio

count = int(os.environ.get("SHADOW_COUNT", "2"))
trials = []
keys = Keys()


def record(case, command, elapsed, valid=True, **values):
    row = dict(
        case=case,
        command=command,
        success=elapsed is not None and valid,
        ms=elapsed,
        **values,
    )
    trials.append(row)
    print("Trial", json.dumps(row), flush=True)
    (home / "trials.json").write_text(json.dumps(trials, indent=2) + "\n")


def enter(command):
    t = time.perf_counter_ns()
    keys.tap()
    until(active, lambda name: name == "Local Shadow", 3)
    opened = ms(t)
    time.sleep(0.12)
    x("type", "--delay", "14", command)
    time.sleep(0.08)
    return keys.post("Return", "-Return"), opened


def press_to_talk(clip):
    pressed = keys.hold()
    try:
        time.sleep(0.68)
        if clip.endswith(("-revise", "-first")):
            assert "Mousepad" in active(), active()
        speak(clip)
        time.sleep(0.13)
    finally:
        released = keys.release()
    return released, pressed


def select_text(select=True):
    x("type", "--delay", "12", "First paragraph")
    x("key", "Return")
    x("type", "--delay", "12", "Northwind prototype")
    if select:
        x("key", "shift+Home")
    time.sleep(0.3)
    document = next(
        n for n in tree(active_frame("soffice")) if n.get_role_name() == "document text"
    )
    paragraph = document.get_child_at_index(1)
    assert A.Text.get_n_selections(paragraph) == int(select)
    return document, paragraph


def run_writer():
    writer()
    controls = writer_controls()
    document, paragraph = select_text()

    def style():
        return A.Text.get_attribute_run(paragraph, 1, True)[0]

    rng = random.Random(20261215)
    for i in range(count):
        cases = ["native", "typed", "voice"]
        rng.shuffle(cases)
        for case in cases:
            label = ("Bold", "Italic", "Underline")[i % 3]
            assert active().endswith("LibreOffice Writer")
            before = snapshot(controls)
            expected = {**before, label: not before[label]}
            attr = {"Bold": "weight", "Italic": "style", "Underline": "underline"}[
                label
            ]
            original = style()
            paint = (
                SelectionPaint(keys, paragraph)
                if os.environ.get("SHADOW_PAINT")
                else None
            )
            extra = {}
            if case == "native":
                key = label[0].lower()
                t = keys.post("Control_L", key, "-" + key, "-Control_L")
            elif case == "typed":
                pressed = time.perf_counter_ns()
                t, extra["tap_to_window_ms"] = enter("Click " + label)
            else:
                extra["voice"] = ("Samantha", "Karen")[i % 2]
                extra["cold"] = i == 0
                t, pressed = press_to_talk(extra["voice"] + "-" + label.lower())
                extra["hold_ms"] = round((t - pressed) / 1e6, 3)
            if paint:
                elapsed, extra["paint_ms"] = paint.observe(
                    t, lambda: style().get(attr), lambda v: v != original.get(attr)
                )
                if case != "native":
                    extra["press_to_paint_ms"] = round(
                        (t - pressed) / 1e6 + extra["paint_ms"], 3
                    )
            else:
                elapsed = observe(
                    t, lambda: style().get(attr), lambda v: v != original.get(attr), 3
                )
            if case != "native" and elapsed is not None:
                extra["press_to_change_ms"] = round((t - pressed) / 1e6 + elapsed, 3)
            if not paint:
                time.sleep(0.18)
            after = snapshot(controls)
            current = style()
            expected_value = {
                "Bold": ("400", "600"),
                "Italic": ("normal", "italic"),
                "Underline": ("none", "single"),
            }[label][expected[label]]
            assert current.get(attr) == expected_value, (
                label,
                current.get(attr),
                expected_value,
            )
            assert text_value(paragraph) == "Northwind prototype"
            assert text_value(document.get_child_at_index(0)) == "First paragraph"
            assert A.Text.get_n_selections(paragraph) == 1
            record(
                case,
                label,
                elapsed,
                current.get(attr) != original.get(attr)
                and after == expected
                and active().endswith("LibreOffice Writer"),
                **extra,
            )


def run_guide():
    from desktop import marker_position, visible_toggle

    writer()
    frame = x("getactivewindow")
    for moved in (False, True):
        if moved:
            x("key", "alt+F10")
            time.sleep(0.25)
            x("windowsize", frame, "1080", "652")
            time.sleep(0.2)
            x("windowmove", frame, "211", "103")
            time.sleep(0.45)
        controls = writer_controls()
        original = snapshot(controls)
        left, top, width, height = visible_toggle(keys, controls["Bold"])
        assert snapshot(controls) == original
        enter("Click Bold")
        at = until(marker_position, bool, 2)
        time.sleep(0.2)
        print("Check guide", moved, at, (left, top, width, height), flush=True)
        assert left <= at[0] < left + width
        assert top + height <= at[1] <= top + height + 12
        assert x("getactivewindow") == frame and snapshot(controls) == original
        until(marker_position, lambda p: p is None, 4)


def document_request(i, clip, text, cold=False):
    if os.environ.get("SHADOW_SPOKEN"):
        voice = ("Samantha", "Karen")[(i // 2 if clip != "insert" else i) % 2]
        t, pressed = press_to_talk(voice + "-" + clip)
        return (
            t,
            pressed,
            dict(voice=voice, hold_ms=round((t - pressed) / 1e6, 3), cold=cold),
        )
    pressed = time.perf_counter_ns()
    t, opened = enter(text)
    return t, pressed, dict(tap_to_window_ms=opened)


def run_viewer():
    viewer()
    field = zoom_field()
    for i in range(count):
        before = zoom_percent(field)
        direction = "out" if i % 2 else "in"
        check = (lambda v: v < before) if i % 2 else (lambda v: v > before)
        t, pressed, extra = document_request(i, direction, "Zoom " + direction, i == 0)
        elapsed = observe(t, lambda: zoom_percent(field), check)
        time.sleep(0.2)
        record(
            "voice_zoom" if "voice" in extra else "zoom",
            direction,
            elapsed,
            check(zoom_percent(field)),
            **extra,
            press_to_change_ms=round((t - pressed) / 1e6 + elapsed, 3)
            if elapsed is not None
            else None,
        )


def run_editor():
    editor()
    node = editor_text()
    for i in range(count):
        before = text_value(node)
        phrase = "Northwind " + str(i + 1)
        submitted, pressed, extra = document_request(i, "insert", "Insert " + phrase)
        window = until(in_review, bool, 3)
        preview = ms(submitted)
        time.sleep(0.15)
        assert text_value(node) == before and active() == "Local Shadow", (
            active(),
            text_value(node),
        )
        assert in_review() == window
        x("mousemove", "--window", window, "548", "320")
        time.sleep(0.08)
        t = keys.click()

        def matches(value):
            if "voice" in extra:
                return (
                    value.startswith(before)
                    and value[len(before) :].lower().removesuffix(".") == "hello there"
                )
            return value == before + phrase

        elapsed = observe(t, lambda: text_value(node), matches)
        time.sleep(0.2)
        record(
            "voice_review" if "voice" in extra else "review",
            "Insert",
            elapsed,
            matches(text_value(node)),
            **extra,
            preview_ms=preview,
            press_to_change_ms=round((t - pressed) / 1e6 + elapsed, 3)
            if elapsed is not None
            else None,
        )
    if os.environ.get("SHADOW_SPOKEN"):
        return
    for _ in range(count):
        before = text_value(node)
        keys.tap()
        until(active, lambda name: name == "Local Shadow", 3)
        time.sleep(0.1)
        t = keys.post("Escape", "-Escape")
        elapsed = observe(t, active, lambda name: "Mousepad" in name)
        time.sleep(0.15)
        record("stop", "Escape", elapsed, text_value(node) == before)


def in_review(previous=None):
    try:
        window = x("getactivewindow")
        if window == previous or x("getwindowname", window) != "Local Shadow":
            return None
        geometry = x("getwindowgeometry", "--shell", window).splitlines()
        if "WIDTH=590" in geometry and x("getactivewindow") == window:
            return window
    except subprocess.CalledProcessError:
        return None
    return None


def review_paint(window, start, pause):
    began = time.perf_counter()
    last = None
    consecutive = 0
    while time.perf_counter() - began < 2:
        pixels = keys.rectangle(int(window), (48, 102, 443, 76))
        at = ms(start)
        digest = hashlib.sha256(pixels).digest()
        if digest != last:
            last = digest
            first = at
            consecutive = 0
        consecutive += 1
        if (
            time.perf_counter() - began >= 0.18
            and consecutive >= 3
            and at - first >= 10
            and len(set(pixels)) > 16
        ):
            assert in_review() == window
            time.sleep(max(0, pause - (time.perf_counter() - began)))
            return first, digest
        time.sleep(0.002)
    raise AssertionError("Review text did not settle in the active window")


def run_drafts():
    editor()
    node = editor_text()
    for i in range(count):
        before = text_value(node)
        voice = ("Samantha", "Karen")[i % 2]
        trigger = os.environ.get("SHADOW_VOICE_DRAFT")
        revise = os.environ.get("SHADOW_REVISE")
        extra = {}
        begin = time.perf_counter_ns()
        if trigger:
            t, pressed = press_to_talk(voice + "-" + trigger)
            extra.update(voice=voice, hold_ms=round((t - pressed) / 1e6, 3))
        else:
            t, extra["tap_to_window_ms"] = enter("Draft from meeting Northwind")
        window = until(in_review, bool, 14)
        elapsed = ms(t)
        assert text_value(node) == before
        extra["preview_paint_ms"], initial = review_paint(window, t, 0.5)
        extra["press_to_preview_ms"] = round((t - begin) / 1e6 + elapsed, 3)
        extra["press_to_preview_paint_ms"] = round(
            (t - begin) / 1e6 + extra["preview_paint_ms"], 3
        )
        if revise:
            old = window
            if revise == "typed":
                x("mousemove", "--window", old, "165", "321")
                keys.click()
                time.sleep(0.12)
                x("type", "--delay", "12", "Keep only the first sentence.")
                time.sleep(0.1)
                x("mousemove", "--window", old, "548", "365")
                keys.click()
                time.sleep(0.2)
                assert text_value(node) == before and x("getactivewindow") == old
                released = keys.post("Return", "-Return")
            else:
                released, pressed = press_to_talk(voice + "-" + revise)
                extra.update(
                    voice=voice,
                    revision_hold_ms=round((released - pressed) / 1e6, 3),
                    review_before_revision_ms=round(
                        (pressed - begin) / 1e6 - extra["press_to_preview_paint_ms"], 3
                    ),
                )
            window = until(lambda: in_review(old), bool, 12)
            extra.update(revision_ms=ms(released))
            extra["revision_paint_ms"], revised = review_paint(window, released, 0.25)
            assert initial != revised and text_value(node) == before
        assert in_review() == window
        x("mousemove", "--window", window, "548", "365")
        time.sleep(0.12)
        approved = keys.click()
        insertion = observe(approved, lambda: text_value(node), lambda v: v != before)
        extra["press_to_change_ms"] = (
            round((approved - begin) / 1e6 + insertion, 3)
            if insertion is not None
            else None
        )
        time.sleep(0.25)
        after = text_value(node)
        output = after.removeprefix(before)
        correct = after.startswith(before) and all(
            word in output.lower()
            for word in ("cobalt", "mira", "thursday", "prototype")
        )
        if revise:
            correct = (
                after.startswith(before)
                and "cobalt" in output.lower()
                and "mira" not in output.lower()
                and "thursday" not in output.lower()
            )
        if not correct:
            print("Check failed", repr(output), flush=True)
        record(
            revise or "meeting",
            trigger or "typed",
            elapsed,
            insertion is not None and correct,
            approval_ms=insertion,
            cold=i == 0,
            **extra,
        )


def run_interruptions(app):
    editor()
    node = editor_text()
    destination = x("getactivewindow")
    expected = "Original synthetic note"
    x("type", "--delay", "12", expected)
    until(lambda: text_value(node), lambda value: value == expected)
    time.sleep(0.32)

    def unchanged(label, pause):
        until(active, lambda title: "Mousepad" in title)
        time.sleep(pause)
        assert x("getactivewindow") == destination and not in_review()
        assert text_value(node) == expected and app.poll() is None
        print("Check", label, flush=True)

    def draft():
        enter("Draft from meeting Northwind")
        window = until(in_review, bool, 12)
        time.sleep(0.27)
        assert text_value(node) == expected and in_review() == window
        return window

    def working():
        if x("getactivewindow") != destination:
            return False
        try:
            ids = x("search", "--onlyvisible", "--name", "^Local Shadow$").splitlines()
            return any("WIDTH=410" in x("getwindowgeometry", "--shell", w) for w in ids)
        except subprocess.CalledProcessError:
            return False

    enter("Draft from meeting Northwind")
    until(working, bool, 3)
    time.sleep(0.2)
    keys.post("Escape", "-Escape")
    unchanged("Escape during cold draft", 4.5)
    for action in ("Escape", "Pointer takeover"):
        window = draft()
        x("mousemove", "--window", window, "165", "321")
        keys.click()
        time.sleep(0.1)
        x(
            "type",
            "--delay",
            "14",
            "Remove the sentence about Mira. Keep the first sentence.",
        )
        time.sleep(0.11)
        assert text_value(node) == expected and in_review() == window
        keys.post("Return", "-Return")
        until(working, bool, 2)
        time.sleep(0.17)
        if action == "Escape":
            keys.post("Escape", "-Escape")
        else:
            x("mousemove", "--sync", "124", "197")
        unchanged(action + " during generated revision", 1.75)
    draft()
    press_to_talk("Samantha-stop")
    unchanged("Speaking stop while revising", 1.3)
    window = draft()
    expected = "New content"
    assert A.EditableText.set_text_contents(node, expected)
    time.sleep(0.2)
    assert in_review() == window
    x("mousemove", "--window", window, "548", "365")
    time.sleep(0.1)
    keys.click()
    unchanged("Blocked stale preview after external edit", 0.77)
    enter("Insert approved")
    window = until(in_review, bool, 3)
    time.sleep(0.24)
    assert text_value(node) == expected and in_review() == window
    x("mousemove", "--window", window, "548", "320")
    time.sleep(0.11)
    keys.click()
    until(lambda: text_value(node), lambda value: value != expected)
    time.sleep(0.23)
    after = text_value(node)
    assert after.count("approved") == 1 and after.replace("approved", "") == expected
    print(
        "Check fresh explicit insertion succeeded once after all interruptions",
        flush=True,
    )


def run_source():
    editor()
    node = editor_text()
    destination = x("getactivewindow")
    before = text_value(node)
    (metadata,) = (home / "meetings").rglob("meta.json")
    details = json.loads(metadata.read_text())
    assert details["title"] == "Northwind check-in"
    notes = metadata.with_name("notes.md")

    def blocked():
        try:
            ids = x("search", "--onlyvisible", "--name", "^Local Shadow$").splitlines()
            return any("WIDTH=510" in x("getwindowgeometry", "--shell", w) for w in ids)
        except subprocess.CalledProcessError:
            return False

    for name, path, change in (
        ("changed source", metadata, json.dumps({**details, "title": "Other"})),
        ("missing notes", notes, None),
    ):
        original = path.read_bytes()
        try:
            if change is None:
                path.unlink()
            else:
                path.write_text(change)
            enter("Draft from meeting Northwind")
            until(blocked, bool)
            assert x("getactivewindow") == destination and text_value(node) == before
            print("Check blocked", name, flush=True)
        finally:
            path.write_bytes(original)

    enter("Draft from meeting Northwind")
    old = until(in_review, bool, 14)
    time.sleep(0.5)
    assert in_review() == old
    x("mousemove", "--window", old, "165", "321")
    keys.click()
    time.sleep(0.12)
    x("type", "--delay", "12", "Keep only the first sentence.")
    keys.post("Return", "-Return")
    revised = until(lambda: in_review(old), bool, 12)
    time.sleep(0.35)
    assert in_review() == revised
    x("mousemove", "--window", revised, "510", "66")
    time.sleep(0.1)
    keys.click()
    until(active, lambda title: title == "LokalBot")
    time.sleep(0.45)
    assert text_value(node) == before
    x("mousemove", "--window", x("getactivewindow"), "660", "294")
    keys.click()
    time.sleep(0.15)
    x("key", "ctrl+a", "ctrl+c")
    time.sleep(0.1)
    visible = subprocess.check_output(["xsel", "-b", "-o"], text=True, timeout=3)
    assert visible.strip() == notes.read_text().strip()
    print("Check Notes editor contains the cited text", flush=True)
    x("windowactivate", "--sync", destination)
    time.sleep(0.3)
    assert not in_review() and text_value(node) == before
    print("Check opening the source after revision cancelled the insertion", flush=True)


def run_without_models():
    writer()
    controls = writer_controls()
    before = snapshot(controls)
    enter("Click Bold")
    until(
        lambda: snapshot(controls),
        lambda state: state == {**before, "Bold": not before["Bold"]},
    )
    print("Check typed command without models", flush=True)
    press_to_talk("Samantha-italic")
    time.sleep(0.6)
    assert snapshot(controls) == {**before, "Bold": not before["Bold"]}
    editor()
    node = editor_text()
    enter("Draft from meeting Northwind")
    time.sleep(1.2)
    assert "Mousepad" in active() and not in_review() and text_value(node) == ""
    assert not list(home.rglob("*.gguf"))
    enter("Insert offline")
    until(in_review, bool, 3)
    time.sleep(0.16)
    assert text_value(node) == ""
    keys.post("Escape", "-Escape")
    time.sleep(0.3)
    assert "Mousepad" in active() and text_value(node) == ""
    print("Check failed closed with no speech or writing model", flush=True)


def run_safety():
    writer()
    first = x("getactivewindow")
    controls = writer_controls()
    before = snapshot(controls)
    x("key", "ctrl+n")
    until(
        active,
        lambda name: name.endswith("LibreOffice Writer")
        and x("getactivewindow") != first,
        5,
    )
    time.sleep(0.55)
    second = x("getactivewindow")
    other = writer_controls()
    untouched = snapshot(other)

    def activate(window):
        x("windowactivate", "--sync", window)
        time.sleep(0.25)
        assert x("getactivewindow") == window

    def unchanged(name):
        time.sleep(0.42)
        assert snapshot(controls) == before and snapshot(other) == untouched, name
        assert active() != "Local Shadow", name
        print("Check", name, flush=True)

    activate(first)
    t, _ = enter("Show Bold")
    unchanged("Read-only guide")
    enter("Click Send")
    time.sleep(0.32)
    assert active() == "Local Shadow"
    keys.post("Escape", "-Escape")
    unchanged("Unknown action and escape")
    for clip in (
        "Samantha-question",
        "Karen-question",
        "Samantha-unsafe",
        "Karen-unsafe",
        "Samantha-stop",
        "Karen-stop",
    ):
        press_to_talk(clip)
        time.sleep(0.65)
        unchanged(clip)
    keys.hold()
    time.sleep(0.7)
    speak("Samantha-bold")
    time.sleep(0.1)
    keys.post("Escape", "-Escape")
    time.sleep(0.1)
    keys.release()
    unchanged("Escape during speech")
    for reason in ("Window switch", "Physical input", "Escape while decoding"):
        press_to_talk("Samantha-bold")
        if reason == "Window switch":
            activate(second)
        elif reason == "Physical input":
            x("mousemove", "--sync", "160", "140")
        else:
            keys.post("Escape", "-Escape")
        unchanged(reason)
        activate(first)
    keys.tap()
    until(active, lambda name: name == "Local Shadow")
    time.sleep(0.12)
    x("type", "--delay", "18", "Click Bold")
    activate(second)
    unchanged("Typed focus loss")
    activate(first)
    document, paragraph = select_text()

    def weight():
        attributes = A.Text.get_attribute_run(paragraph, 1, True)
        return attributes[0].get("weight")

    initial = weight()
    t, _ = enter("Click Bold")
    elapsed = observe(t, lambda: snapshot(controls), lambda s: s["Bold"])
    time.sleep(0.3)
    print(
        "Check selected text",
        elapsed,
        initial,
        weight(),
        snapshot(controls),
        flush=True,
    )
    assert elapsed is not None and snapshot(other) == untouched and weight() != initial
    assert text_value(paragraph) == "Northwind prototype"
    assert text_value(document.get_child_at_index(0)) == "First paragraph"
    enter("Turn on Bold")
    time.sleep(0.3)
    assert snapshot(controls)["Bold"] and snapshot(other) == untouched
    editor()
    node = editor_text()
    enter("Insert click Send")
    time.sleep(0.35)
    assert text_value(node) == "" and active() == "Local Shadow"
    keys.post("Escape", "-Escape")
    time.sleep(0.25)
    assert text_value(node) == ""
    print("Check cancelled review", flush=True)
    enter("Insert original")
    time.sleep(0.35)
    assert text_value(node) == "" and active() == "Local Shadow"
    x("key", "ctrl+a")
    x("type", "--delay", "25", "Click Send")
    time.sleep(0.14)
    assert text_value(node) == ""
    window = x("getactivewindow")
    x("mousemove", "--window", window, "548", "320")
    time.sleep(0.1)
    x("click", "1")
    time.sleep(0.35)
    assert text_value(node) == "Click Send", text_value(node)
    print("Check edited approval is literal text", flush=True)


def memory_snapshot(app, stage):
    from pathlib import Path

    time.sleep(0.45)
    pids = set()
    pending = [app.pid]
    rss = pss = 0
    while pending:
        pid = pending.pop()
        if pid in pids:
            continue
        proc = Path("/proc") / str(pid)
        for path in (proc / "task").glob("*/children"):
            try:
                pending.extend(map(int, path.read_text().split()))
            except FileNotFoundError:
                continue
        try:
            rows = (proc / "smaps_rollup").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            continue
        rss += int(next(row for row in rows if row.startswith("Rss:")).split()[1])
        pss += int(next(row for row in rows if row.startswith("Pss:")).split()[1])
        pids.add(pid)
    assert app.poll() is None and app.pid in pids and rss >= pss > 0
    print(
        "Memory",
        json.dumps(dict(stage=stage, processes=len(pids), pss_kib=pss, rss_kib=rss)),
        flush=True,
    )


def run_memory(app):
    editor()
    node = editor_text()
    memory_snapshot(app, "idle")
    for stage in ("typed", "speech", "draft"):
        if stage == "typed":
            enter("Insert hello")
        else:
            press_to_talk(
                "Samantha-insert" if stage == "speech" else "Samantha-yesterday"
            )
        until(in_review, bool, 14)
        assert text_value(node) == ""
        memory_snapshot(app, stage)
        keys.post("Escape", "-Escape")
        until(active, lambda title: "Mousepad" in title)
        time.sleep(0.22)
        assert text_value(node) == ""


def run(app):
    time.sleep(2.6)
    if os.environ.get("SHADOW_LIVE"):
        if os.environ.get("SHADOW_CASE") == "briefing":
            from briefing import exercise_writer

            exercise_writer(app, keys, record)
            return
        if os.environ.get("SHADOW_CASE") == "compare":
            from comparison import compare

            compare(app, keys, record)
            return
        from live import exercise

        exercise(app, keys, count, record, select_text, memory_snapshot)
        if os.environ.get("SHADOW_DIRECT_ONLY"):
            from comparison import loaded

            assert not loaded(app.pid), "A direct control loaded a generative model"
        assert all(row["success"] for row in trials)
        return
    if os.environ.get("SHADOW_MEMORY"):
        run_memory(app)
        return
    if os.environ.get("SHADOW_NO_MODELS"):
        run_without_models()
        return
    if os.environ.get("SHADOW_GUIDE"):
        run_guide()
        return
    if os.environ.get("SHADOW_SAFETY"):
        run_safety()
        return
    if os.environ.get("SHADOW_INTERRUPTS"):
        run_interruptions(app)
        return
    if os.environ.get("SHADOW_SOURCE"):
        run_source()
        return
    if os.environ.get("SHADOW_DRAFT"):
        run_drafts()
        assert all(row["success"] for row in trials)
        return
    if not os.environ.get("SHADOW_SPOKEN"):
        run_writer()
    if os.environ.get("SHADOW_PAINT"):
        assert all(row["success"] for row in trials)
        return
    run_viewer()
    run_editor()
    assert all(row["success"] for row in trials)


def launch():
    settings = dict(
        onboardingCompleted=True,
        gettingStartedDismissed=True,
        checkForUpdates=False,
        trackingEnabled=False,
        codingAgentEvidenceEnabled=False,
        dayDigestAutoEnabled=False,
        semanticSearchEnabled=False,
        personalLearningEnabled=False,
        companionSharingEnabled=False,
        memoryRoutinesEnabled=False,
        fileSearchEnabled=False,
        calendarDetectionEnabled=False,
        quickRecallEnabled=False,
        dictationEnabled=False,
        cotypingEnabled=False,
        autoRecordMode="Never auto-record",
        shadowLocalEnabled=True,
        shadowLiveEnabled=bool(os.environ.get("SHADOW_LIVE"))
        and not os.environ.get("SHADOW_PREVIOUS"),
        shadowLiveModel=os.environ.get("SHADOW_LIVE_MODEL", "automatic"),
        shadowControlEnabled=not os.environ.get("SHADOW_GUIDE"),
        shadowMeetingsEnabled=bool(os.environ.get("SHADOW_DRAFT")),
        builtInModelID="qwen3.5-2b-lokalbot-v4",
        launchAtLogin=False,
        transcriptionModel="qwen3-asr-0.6b-lokalbot-v1",
        llamaBackend="cpu",
    )
    if os.environ.get("SHADOW_LIVE"):
        settings.update(
            dreamingEnabled=os.environ.get("SHADOW_CASE") == "canvas", dreamingHour=0
        )
    if os.environ.get("SHADOW_CASE") == "excluded":
        settings["excludedApps"] = "Mousepad,mousepad"
    audit = bool(os.environ.get("SHADOW_AUDIT"))
    if audit:
        origin = "https://shadow-benchmark.invalid"
        settings.update(
            summarizerBackend="OpenAI-compatible server",
            openAIBaseURL=origin + "/v1",
            openAIModel="synthetic-remote",
            approvedRemoteInferenceOrigins=[origin],
            remoteTranscriptionBaseURL=origin + "/v1",
            remoteTranscriptionModel="synthetic-asr",
            approvedRemoteTranscriptionOrigins=[origin],
        )
        subprocess.run(
            ["xsel", "-b", "-i"],
            input="Synthetic clipboard sentinel",
            text=True,
            check=True,
            timeout=3,
        )
    (home / "settings.json").write_text(json.dumps(settings))
    seed = os.environ.copy()
    if os.environ.get("SHADOW_CASE") == "compare":
        from comparison import sample_notes

        seed["SHADOW_SAMPLE_NOTES"] = sample_notes(int(os.environ["SHADOW_VARIANT"]))
    subprocess.run(
        [binary + "examples/shadow_control"],
        env=seed,
        stdin=subprocess.DEVNULL,
        stdout=log,
        stderr=log,
        check=True,
    )
    os.environ["RUST_LOG"] = "warn"
    os.environ["VK_DRIVER_FILES"] = "/usr/share/vulkan/icd.d/lvp_icd.json"
    os.environ["LP_NUM_THREADS"] = "3"
    executable = binary + "lokalbot"
    if os.environ.get("SHADOW_PREVIOUS"):
        executable = "Local/ShadowControlBench/baseline/lokalbot"
    command = [executable, "--lokalbot-storage-root", home]
    if audit:
        command = [
            "strace",
            "-D",
            "-f",
            "--seccomp-bpf",
            "-qq",
            "-s",
            "0",
            "-e",
            "trace=connect,sendto,sendmsg",
            "-o",
            home / "connections.log",
            "--",
            *command,
        ]
    app = start(*command)
    try:
        run(app)
    finally:
        print("LokalBot exit before cleanup", app.poll())
        app.terminate()
        app.wait(timeout=20)
    if audit:
        import ipaddress
        import re

        rows = (home / "connections.log").read_text().splitlines()
        sockets = [row for row in rows if "sa_family=AF_INET" in row]
        destinations = set()
        for row in sockets:
            matches = re.findall(r'"([0-9a-fA-F.:]+)"', row)
            assert len(matches) == 1 and ipaddress.ip_address(matches[0]).is_loopback, (
                row
            )
            destinations.add(matches[0])
        if os.environ.get("SHADOW_CASE") == "excluded":
            assert not sockets
        elif not os.environ.get("SHADOW_NO_MODELS"):
            assert sockets
        print("Check network", len(sockets), sorted(destinations))
        clipboard = subprocess.check_output(["xsel", "-b", "-o"], text=True, timeout=3)
        assert clipboard == "Synthetic clipboard sentinel"
        logs = [home / "desktop.log", *list((home / "logs").glob("*.log"))]
        for path in logs:
            body = path.read_text(errors="replace").lower()
            for marker in (
                "northwind",
                "cobalt",
                "mira will",
                "briskmaple",
                "the experimental collaboration",
                "to this invitation",
                "click bold",
                "click underline",
                "click italic",
                "keep only the first sentence",
                "confirm insert",
                "insert the draft",
                "what is the project name",
                "insert hello there",
                "select northwind",
                "what changed on screen",
                "what color is the large shape",
                "the large shape is",
                "data:image/jpeg;base64",
            ):
                assert marker not in body, path.name
        assert not list(home.rglob("*.wav"))
        print("Check clipboard, audio files and logs", len(logs))


init()
with virtual_audio(home, log):
    launch()
