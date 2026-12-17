import importlib
import os
from pathlib import Path

import gi
from PIL import Image, ImageDraw, ImageFont

gi.require_version("Gtk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
Pixbuf = importlib.import_module("gi.repository.GdkPixbuf")
Gtk = importlib.import_module("gi.repository.Gtk")
GLib = importlib.import_module("gi.repository.GLib")
home = Path(os.environ["LOKALBOT_SHADOW_BENCH"])
assert home == Path.home() and (home / "synthetic-only").is_file()
assert os.environ["DISPLAY"].startswith(":")
window = Gtk.Window(title="Preview")
window.set_default_size(850, 560)
window.move(280, 50)
window.connect("destroy", Gtk.main_quit)
view = Gtk.Image()
view.set_can_focus(True)
palette = {
    "blue": (0.02, 0.26, 0.94),
    "red": (0.94, 0.03, 0.08),
    "green": (0.05, 0.70, 0.12),
    "blocked": (1.0, 1.0, 1.0),
}
color = "blue"


def paint():
    image = Image.new("RGB", (850, 560), "white")
    draw = ImageDraw.Draw(image)
    rgb = tuple(round(component * 255) for component in palette[color])
    draw.rectangle((215, 80, 635, 430), fill=rgb)
    font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 36)
    if color == "blocked":
        draw.text((130, 200), "password=BriskMaple2026", font=font, fill="black")
    else:
        draw.text((240, 454), "Project Northwind", font=font, fill="#101525")
    data = GLib.Bytes.new(image.tobytes())
    view.set_from_pixbuf(
        Pixbuf.Pixbuf.new_from_bytes(
            data, Pixbuf.Colorspace.RGB, False, 8, 850, 560, 850 * 3
        )
    )
    (home / "drawn").write_text(color)


def update():
    global color
    requested = home / "next"
    if requested.exists():
        value = requested.read_text().strip()
        if value in palette and color != value:
            color = value
            paint()
    return True


paint()
window.add(view)
window.show_all()
view.grab_focus()
window.present()
GLib.timeout_add(25, update)
Gtk.main()
