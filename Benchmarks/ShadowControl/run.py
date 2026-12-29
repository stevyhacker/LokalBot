import json
import subprocess
import time

from desktop import (
    active,
    binary,
    editor,
    editor_text,
    init,
    log,
    snapshot,
    text_value,
    until,
    viewer,
    writer,
    writer_controls,
    x,
    zoom_field,
    zoom_percent,
)

init()
proc = subprocess.Popen(
    [binary + "examples/shadow_control"],
    text=True,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=log,
)
assert json.loads(proc.stdout.readline())["ready"]
steps = []


def step(command, expected):
    proc.stdin.write(command + "\n")
    proc.stdin.flush()
    data = json.loads(proc.stdout.readline())
    if data["result"] != expected:
        raise AssertionError((command, expected, data["result"]))
    steps.append(data)
    print("Verified", command, expected, flush=True)


def documents():
    editor()
    node = editor_text()
    step("excluded", "Private")
    step("guide", "Bound")
    step("Insert hello", "Unsupported")
    step("bind", "Bound")
    step("Insert unapproved", "Review")
    assert text_value(node) == ""
    step("stop", "Stopped")
    step("approve", "Cancelled")
    step("approve", "ReviewRequired")
    assert text_value(node) == ""
    step("bind", "Bound")
    step("Insert Revisión ✓", "Review")
    assert text_value(node) == ""
    step("approve", "Inserted")
    step("approve", "ReviewRequired")
    assert text_value(node) == "Revisión ✓"
    step("bind", "Bound")
    step("Insert changed", "Review")
    x("key", "Home")
    time.sleep(0.15)
    step("approve", "Changed")
    assert text_value(node) == "Revisión ✓"
    step("bind", "Bound")
    step("Insert stale", "Review")
    x("type", "--delay", "20", "edited ")
    time.sleep(0.15)
    step("approve", "Changed")
    assert text_value(node) == "edited Revisión ✓"
    x("key", "ctrl+a")
    time.sleep(0.15)
    step("bind", "Bound")
    step("Insert replace", "Unsupported")
    assert text_value(node) == "edited Revisión ✓"


def formatting():
    writer()
    controls = writer_controls()
    first = x("getactivewindow")
    before = snapshot(controls)
    assert not any(before.values())
    step("excluded", "Private")
    step("guide", "Bound")
    step("Click Bold", "Located")
    step("bind", "Bound")
    step("Show Italic", "Located")
    step("bind", "Bound")
    step("arm", "Armed")
    x("mousemove", "--sync", "120", "130")
    time.sleep(0.08)
    step("Click Bold", "Changed")
    step("bind", "Bound")
    step("stop", "Stopped")
    step("Click Bold", "Cancelled")
    step("bind", "Bound")
    step("Should I click bold?", "Unsupported")
    assert snapshot(controls) == before
    step("bind", "Bound")
    step("Turn on Bold", ["Bold", True])
    step("bind", "Bound")
    step("Turn on Bold", "AlreadySet")
    assert snapshot(controls) == {**before, "Bold": True}
    step("bind", "Bound")
    x("key", "ctrl+b")
    time.sleep(0.16)
    step("Click Bold", "Changed")
    assert snapshot(controls) == before
    step("bind", "Bound")
    x("key", "ctrl+n")
    until(
        active,
        lambda title: title.endswith("LibreOffice Writer")
        and x("getactivewindow") != first,
    )
    time.sleep(0.5)
    second = writer_controls()
    other = snapshot(second)
    step("Click Bold", "Changed")
    assert snapshot(second) == other and snapshot(controls) == before
    step("bind", "Bound")
    step("Click Italic", ["Italic", True])
    assert (
        snapshot(second) == {**other, "Italic": True} and snapshot(controls) == before
    )


def pdf():
    viewer()
    field = zoom_field()
    level = zoom_percent(field)
    step("excluded", "Private")
    step("guide", "Bound")
    step("Zoom in", "Located")
    assert zoom_percent(field) == level
    step("bind", "Bound")
    step("Zoom in", "Zoom in")
    assert zoom_percent(field) > level
    step("bind", "Bound")
    step("Zoom out", "Zoom out")
    assert zoom_percent(field) == level


try:
    documents()
    formatting()
    pdf()
    print("Verified", len(steps), "production driver results", flush=True)
finally:
    proc.stdin.close()
    assert proc.wait(15) == 0
