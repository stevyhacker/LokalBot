import ctypes as c
import importlib
import os
from pathlib import Path
import subprocess
import time

import gi

gi.require_version("Atspi", "2.0")
A = importlib.import_module("gi.repository.Atspi")

home = Path(os.environ["LOKALBOT_SHADOW_BENCH"])
assert home == Path.home() and (home / "synthetic-only").is_file()
assert os.environ["DISPLAY"].startswith(":")
log = open(home / "desktop.log", "w")
binary = "LinuxWindows/target/" + os.environ.get("SHADOW_BUILD", "release") + "/"


def start(*cmd):
    return subprocess.Popen(cmd, stdout=log, stderr=log)


def x(*args):
    return subprocess.check_output(
        ["xdotool", *args], text=True, timeout=4, stderr=log
    ).strip()


def active():
    try:
        return x("getactivewindow", "getwindowname")
    except subprocess.CalledProcessError:
        return ""


def until(probe, target, limit=5):
    deadline = time.monotonic() + limit
    while time.monotonic() < deadline:
        item = probe()
        if target(item):
            return item
        time.sleep(0.03)
    raise RuntimeError((item, active()))


def tree(node):
    yield node
    if node.get_role_name() in (
        "menu",
        "menu bar",
        "document text",
        "document frame",
        "list",
        "table",
        "tree",
    ):
        return
    for i in range(min(node.get_child_count(), 100)):
        child = node.get_child_at_index(i)
        if child is not None and child.get_state_set().contains(A.StateType.SHOWING):
            yield from tree(child)


def target_app(name):
    desk = A.get_desktop(0)
    for i in range(desk.get_child_count()):
        app = desk.get_child_at_index(i)
        if app.get_name() == name:
            return app
    raise RuntimeError(name)


def active_frame(name):
    app = target_app(name)
    for i in range(app.get_child_count()):
        window = app.get_child_at_index(i)
        window.clear_cache()
        if window.get_state_set().contains(A.StateType.ACTIVE):
            return window
    raise RuntimeError("No active document")


def writer_controls():
    controls = {}
    for node in tree(active_frame("soffice")):
        if node.get_role_name() == "toggle button" and node.get_name() in (
            "Bold",
            "Italic",
            "Underline",
        ):
            controls[node.get_name()] = node
    assert len(controls) == 3, list(controls)
    return controls


def editor_text():
    return next(
        node
        for node in tree(active_frame("mousepad"))
        if node.get_role_name() == "text"
        and node.get_state_set().contains(A.StateType.EDITABLE)
    )


def zoom_field():
    frame = active_frame("evince")
    parent = next(node for node in tree(frame) if node.get_name() == "Set zoom level")
    return parent.get_child_at_index(0)


def text_value(node):
    return A.Text.get_text(node, 0, -1)


def zoom_percent(node):
    return float(text_value(node).strip(" %").replace(",", "."))


def snapshot(controls):
    return {
        label: bool(A.Value.get_current_value(node)) for label, node in controls.items()
    }


def writer():
    start(
        "soffice",
        "-env:UserInstallation=" + (home / "writer").as_uri(),
        "--writer",
        "--nologo",
        "--norestore",
        "--nofirststartwizard",
    )
    until(active, lambda name: name.endswith("LibreOffice Writer"), 12)
    time.sleep(1)
    x("key", "Escape")
    time.sleep(0.5)


def viewer():
    (home / "doc.txt").write_text("Public synthetic PDF")
    subprocess.run(
        [
            "soffice",
            "-env:UserInstallation=" + (home / "convert").as_uri(),
            "--headless",
            "--convert-to",
            "pdf",
            "--outdir",
            home,
            home / "doc.txt",
        ],
        stdout=log,
        stderr=log,
        check=True,
    )
    start("evince", home / "doc.pdf")
    until(active, lambda n: "doc.pdf" in n, 8)
    time.sleep(0.7)


def editor():
    start("mousepad", "--disable-server")
    until(active, lambda n: "Mousepad" in n, 8)
    time.sleep(0.7)


def init():
    start("xfwm4", "--compositor=off")
    time.sleep(0.4)
    start(
        "dbus-send",
        "--session",
        "--dest=org.a11y.Bus",
        "--type=method_call",
        "/org/a11y/bus",
        "org.freedesktop.DBus.Properties.Set",
        "string:org.a11y.Status",
        "string:IsEnabled",
        "variant:boolean:true",
    )
    A.init()


def ms(t):
    return round((time.perf_counter_ns() - t) / 1e6, 3)


def observe(t, probe, condition, limit=2.0):
    while ms(t) < limit * 1000:
        if condition(probe()):
            return ms(t)
        time.sleep(0.001)
    return None


class Keys:
    def __init__(self):
        self.x11 = c.CDLL("libX11.so.6")
        self.xtest = c.CDLL("libXtst.so.6")
        self.x11.XOpenDisplay.restype = c.c_void_p
        self.display = c.c_void_p(self.x11.XOpenDisplay(None))
        assert self.display.value
        self.codes = {
            name: self.x11.XKeysymToKeycode(
                self.display, self.x11.XStringToKeysym(name.encode())
            )
            for name in ("Control_L", "Alt_L", "j", "Return", "Escape", "b", "i", "u")
        }
        assert all(self.codes.values())

    def rectangle(self, window, region):
        self.x11.XGetImage.restype = c.POINTER(_XImage)
        pic = self.x11.XGetImage(self.display, window, *region, c.c_ulong(-1), 2)
        assert pic
        try:
            data = pic.contents
            assert data.bits_per_pixel == 32 and data.bytes_per_line == data.width * 4
            return c.string_at(data.data, data.bytes_per_line * data.height)
        finally:
            self.x11.XDestroyImage(pic)

    def post(self, *events):
        t = time.perf_counter_ns()
        for event in events:
            key = event.lstrip("-")
            if not self.xtest.XTestFakeKeyEvent(
                self.display, self.codes[key], int(not event.startswith("-")), 0
            ):
                raise RuntimeError("XTest failed")
        self.x11.XFlush(self.display)
        return t

    def click(self):
        t = time.perf_counter_ns()
        for down in (1, 0):
            if not self.xtest.XTestFakeButtonEvent(self.display, 1, down, 0):
                raise RuntimeError("XTest button failed")
        self.x11.XFlush(self.display)
        return t

    def hold(self):
        return self.post("Control_L", "Alt_L", "j")

    def release(self):
        return self.post("-j", "-Alt_L", "-Control_L")

    def tap(self):
        self.hold()
        time.sleep(0.06)
        self.release()


class _XImage(c.Structure):
    _fields_ = [
        ("width", c.c_int),
        ("height", c.c_int),
        ("xoffset", c.c_int),
        ("format", c.c_int),
        ("data", c.c_void_p),
        ("byte_order", c.c_int),
        ("bitmap_unit", c.c_int),
        ("bitmap_bit_order", c.c_int),
        ("bitmap_pad", c.c_int),
        ("depth", c.c_int),
        ("bytes_per_line", c.c_int),
        ("bits_per_pixel", c.c_int),
    ]


class SelectionPaint:
    def __init__(self, keys, paragraph):
        from hashlib import sha256

        self.hash = sha256
        assert text_value(paragraph) == "Northwind prototype"
        assert A.Text.get_n_selections(paragraph) == 1
        first = A.Text.get_character_extents(paragraph, 2, A.CoordType.WINDOW)
        last = A.Text.get_character_extents(paragraph, 14, A.CoordType.WINDOW)
        assert (
            0 < first.x < last.x < 1440 and 0 < first.y < first.y + first.height < 900
        )
        assert first.y == last.y and 12 < last.x - first.x < 400 and first.height < 100
        self.region = (first.x, first.y, last.x - first.x, first.height)
        self.keys = keys
        assert active().endswith("LibreOffice Writer")
        self.client = c.c_ulong(int(x("getactivewindow")))
        self.before = self.frame()
        self.samples = []

    def frame(self):
        return self.hash(self.keys.rectangle(self.client, self.region)).digest()

    def observe(self, start, probe, condition):
        elapsed = None
        while ms(start) < 3000:
            digest = self.frame()
            at = ms(start)
            self.samples.append((digest, at))
            if elapsed is None and condition(probe()):
                elapsed = ms(start)
            if elapsed is not None and at > elapsed + 150:
                break
            time.sleep(0.001)
        after = self.frame()
        assert elapsed is not None, "No formatting change reported by Writer"
        assert after != self.before, (
            "No visible change in the selected Writer text",
            self.region,
            elapsed,
            len(set(d for d, _ in self.samples)),
        )
        assert all(digest == after for digest, _ in self.samples[-3:]), (
            "Unstable rendering"
        )
        return elapsed, next(at for digest, at in self.samples if digest == after)


def visible_toggle(keys, control):
    assert active().endswith("LibreOffice Writer")
    rect = A.Component.get_extents(control, A.CoordType.SCREEN)
    region = (rect.x, rect.y - 4, rect.width, rect.height + 54)
    assert 8 <= rect.width <= 88 and 8 <= rect.height <= 88
    assert 0 <= rect.x <= 1440 - rect.width and 4 <= rect.y <= 850 - rect.height
    keys.x11.XDefaultRootWindow.restype = c.c_ulong
    root = c.c_ulong(keys.x11.XDefaultRootWindow(keys.display))

    def sample():
        return memoryview(keys.rectangle(root, region)).cast("I")

    before = sample()
    keys.post("Control_L", "b", "-b", "-Control_L")
    time.sleep(0.24)
    after = sample()
    keys.post("Control_L", "b", "-b", "-Control_L")
    time.sleep(0.24)
    rows = []
    for y in range(region[3]):
        line = range(y * rect.width, (y + 1) * rect.width)
        if sum(before[i] != after[i] for i in line) > rect.width // 5:
            if not rows or rows[-1][1] < y - 1:
                rows.append([y, y])
            rows[-1][1] = y
    top, bottom = max(rows, key=lambda pair: pair[1] - pair[0])
    assert abs((bottom - top + 1) - rect.height) <= 4, rows
    return rect.x, region[1] + top, rect.width, bottom - top + 1


def marker_position():
    try:
        ids = x("search", "--onlyvisible", "--name", "^Local Shadow$").splitlines()
        for xid in ids:
            geometry = dict(
                row.split("=", 1)
                for row in x("getwindowgeometry", "--shell", xid).splitlines()
            )
            if geometry["WIDTH"] == "164" and geometry["HEIGHT"] == "44":
                return int(geometry["X"]) + 82, int(geometry["Y"])
    except subprocess.CalledProcessError:
        return None
    return None
