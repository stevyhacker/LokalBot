import ctypes
import os
import subprocess
import sys


def check(size):
    if os.stat("/dev/console").st_uid != os.getuid():
        sys.exit("The runner does not own the console")
    cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    display = cg.CGMainDisplayID()
    if not cg.CGDisplayIsActive(display) or cg.CGDisplayIsAsleep(display):
        sys.exit("The display is inactive")
    actual = f"{cg.CGDisplayPixelsWide(display)}x{cg.CGDisplayPixelsHigh(display)}"
    if actual != size:
        sys.exit(f"Expected a {size} display, got {actual}")
    status = subprocess.check_output(["/usr/bin/automationmodetool"], text=True)
    if "DOES NOT REQUIRE user authentication" not in status:
        sys.exit("Unattended UI automation is unavailable")
    print(f"UI automation available on the runner's {actual} desktop")


if __name__ == "__main__":
    check(sys.argv[1])
