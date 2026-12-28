#!/usr/bin/env python3
"""Runs the Android app against a stand-in computer on a running emulator:
opens the QR scanner, pairs, syncs the library, opens every screen, asks a
question, records, and sends the recordings, including one cut off by a
force-stop and one made while the computer is away, and syncs a large library over a connection
that keeps dropping. Before that, it cancels a
pairing on the phone and then allows it on the computer, which has to stand.

The emulator's microphone is silent, so this proves the recorder, the service
and the upload, not how speech sounds. Give it the release APK, because that's
what ships and what code shrinking can break:

    python3 Companion/e2e/android_trip.py \
        --apk Companion/android/app/build/outputs/apk/release/app-release-unsigned.apk \
        --host LinuxWindows/target/debug/examples/companion_host \
        --out /tmp/android-e2e
"""

import argparse
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
import xml.etree.ElementTree as ElementTree
from itertools import groupby
from pathlib import Path

from harness import (
    Failure,
    StandInHost,
    check,
    finish_over_a_connection_that_keeps_dropping,
    free_port,
    read_adts,
    sample_library,
    step,
    tap_until,
    wait_until,
)

PACKAGE = "me.dotenv.lokalbot.companion"
APP_NAME = "LokalBot"
NOT_RESPONDING = re.compile(r"(.+) isn['’]t responding")
RECORDING_SECONDS = 12


def adb(*args, check_result=True, timeout=120):
    result = subprocess.run(["adb", *args], capture_output=True, text=True, timeout=timeout)
    if check_result and result.returncode != 0:
        raise Failure(f"adb {' '.join(args)} failed: {result.stderr.strip() or result.stdout.strip()}")
    return result.stdout


def shell(command, **kwargs):
    return adb("shell", command, **kwargs)


def signed(apk, out):
    """An unsigned release APK can't be installed, so it takes the debug key."""
    if "unsigned" not in apk.name:
        return apk
    build_tools = sorted(
        (Path(os.environ["ANDROID_HOME"]) / "build-tools").iterdir(),
        key=lambda path: [int(part) if part.isdigit() else 0 for part in path.name.split(".")],
    )[-1]
    target = out / "app-release-signed.apk"
    subprocess.run(
        [
            str(build_tools / "apksigner"), "sign",
            "--ks", str(Path.home() / ".android/debug.keystore"),
            "--ks-pass", "pass:android",
            "--out", str(target),
            str(apk),
        ],
        check=True,
    )
    return target


def nodes():
    shell("uiautomator dump /data/local/tmp/ui.xml", check_result=False)
    xml = adb("exec-out", "cat", "/data/local/tmp/ui.xml", check_result=False)
    try:
        root = ElementTree.fromstring(xml)
    except ElementTree.ParseError:
        return []
    found = []
    for node in root.iter("node"):
        label = node.get("text") or node.get("content-desc") or ""
        bounds = tuple(int(number) for number in re.findall(r"\d+", node.get("bounds", "")))
        if label and len(bounds) == 4:
            found.append((label, bounds))
    return found


def screen():
    """What's on screen, as nodes() reads it. A busy emulator can stop System
    UI answering for a while, and Android then covers the app with a dialog
    offering to close it; this presses Wait and reports an empty screen, so the
    caller looks again."""
    found = nodes()
    return [] if answered_not_responding(found, press) else found


def answered_not_responding(found, press):
    """Presses Wait on Android's "... isn't responding" dialog when it names
    something other than the app, and fails the run when it names the app."""
    title = next(filter(None, (NOT_RESPONDING.fullmatch(label) for label, _ in found)), None)
    wait = match(found, "Wait")
    if title is None or wait is None or match(found, "Close app") is None:
        return False
    if title[1] == APP_NAME:
        raise Failure(f'Android shows "{title[0]}": the app stopped answering.')
    press(wait)
    print(f'    pressed Wait on "{title[0]}"', flush=True)
    return True


def match(found, text, contains=False):
    for label, bounds in found:
        if label == text or (contains and text in label):
            return bounds
    return None


def find(text, contains=False):
    return match(screen(), text, contains)


def wait_for(text, contains=False, timeout=45):
    """The whole screen, once it shows the text."""

    def probe():
        found = screen()
        return found if match(found, text, contains) else None

    return wait_until(f'"{text}" on screen', probe, timeout)


def press(bounds):
    left, top, right, bottom = bounds
    shell(f"input tap {(left + right) // 2} {(top + bottom) // 2}")


def tap(text, contains=False, then=None, then_contains=False, timeout=45):
    """Taps the text. Given `then`, the text the tap brings up, it waits for
    that too, and taps again while the screen is exactly as it was before the
    tap, which means the emulator dropped it."""
    before = wait_for(text, contains, timeout)
    bounds = match(before, text, contains)
    if then is None:
        press(bounds)
        return
    tap_and_wait(text, before, bounds, then, then_contains, timeout)


def tap_and_wait(text, before, bounds, then, then_contains=False, timeout=45):
    tap_until(
        f'"{then}" on screen after tapping "{text}"',
        lambda: press(bounds),
        screen,
        arrived=lambda found: match(found, then, then_contains),
        unchanged=lambda found: found == before,
        timeout=timeout,
    )


def launch():
    shell(f"am start -n {PACKAGE}/.MainActivity")


def relaunch():
    shell(f"am force-stop {PACKAGE}")
    launch()


def ready_the_app(apk):
    step("Install the app")
    shell("input keyevent 82", check_result=False)
    adb("uninstall", PACKAGE, check_result=False)
    print(adb("install", "-r", str(apk)).strip().splitlines()[-1], flush=True)
    for permission in ("CAMERA", "RECORD_AUDIO", "POST_NOTIFICATIONS"):
        shell(f"pm grant {PACKAGE} android.permission.{permission}")
    adb("logcat", "-b", "all", "-c", check_result=False)


def keep_a_pairing_allowed_after_cancelling(host):
    """Cancel can't interrupt the wait for the computer's answer. If the person
    then allows the device there, both sides are paired, so the phone has to
    save the pairing and sync like any other."""
    step("Cancel a pairing on the phone, then allow it on the computer")
    adb("reverse", f"tcp:{host.port}", f"tcp:{host.port}")
    link = shlex.quote(host.pairing_link())
    shell(f"am start -a android.intent.action.VIEW -d {link} {PACKAGE}")
    tap("Pair", then="Approve this device on", then_contains=True)
    wait_until("the computer to ask about the device", host.is_asking, 45)
    tap("Cancel", then="Try it without a computer")
    host.allow()
    wait_for("Meetings", timeout=60)
    titles = {record["body"]["title"] for record in sample_library() if record["kind"] == "meeting"}
    tap("Meetings")
    wait_until("a meeting from the computer", lambda: next((label for label, _ in screen() if label in titles), None), 60)
    check(True, "the library opened and synced")
    relaunch()
    found = wait_for("Meetings", timeout=60)
    check(match(found, "Try it without a computer") is None, "the pairing is still there after a restart")
    assert_no_crashes()
    adb("reverse", "--remove", f"tcp:{host.port}", check_result=False)


def open_the_scanner():
    step("Open the QR scanner")
    launch()
    tap("Pair with your computer", then="Or paste the pairing link")
    time.sleep(5)
    assert_no_crashes()


def pair_and_sync(host):
    step("Pair through the link a QR code holds, then sync the library")
    adb("reverse", f"tcp:{host.port}", f"tcp:{host.port}")
    link = shlex.quote(host.pairing_link())
    shell(f"am start -a android.intent.action.VIEW -d {link} {PACKAGE}")
    tap("Pair")
    wait_until("the computer to approve the device", lambda: 'approved automatically' in host.text(), 45)
    tap("Meetings")


def open_newest_meeting():
    meetings = sorted(
        (record["body"] for record in sample_library() if record["kind"] == "meeting"),
        key=lambda meeting: meeting["startedAt"],
        reverse=True,
    )
    titles = [meeting["title"] for meeting in meetings]

    def ready():
        found = screen()
        bounds = newest_meeting_bounds(found, titles)
        if bounds:
            return found, bounds

    before, bounds = wait_until("the newest meetings at the top", ready, 60)
    check(True, f'the synced library starts with "{titles[0]}"')
    tap_and_wait(titles[0], before, bounds, "Transcript")
    return meetings[0]


def newest_meeting_bounds(found, titles):
    rows = sorted((node for node in found if node[0] in titles), key=lambda node: node[1][1])
    if rows and [title for title, _ in groupby(rows, key=lambda node: node[0])][:2] == titles[:2]:
        return rows[0][1]


def go_to(section):
    if not find(section):
        tap("More", then=section)
    tap(section)


def open_every_screen():
    step("Open every screen, because code shrinking can break any of them")
    meeting = open_newest_meeting()
    opening = next(
        record["body"]["segments"][0]["text"]
        for record in sample_library()
        if record["kind"] == "transcript" and record["key"] == meeting["id"]
    )
    tap("Share meeting", then="Copy")
    tap("Recap", then="HTML")
    tap("HTML", then="Include the transcript")
    wait_for("Export")
    tap("Done", then="Transcript")
    tap("Transcript", then=opening, then_contains=True)
    shell("input keyevent 4")
    for section in ("Today", "Actions", "Timeline", "People", "Projects", "Settings"):
        go_to(section)
        time.sleep(1)
    assert_no_crashes()
    go_to("Meetings")


def ask_a_question():
    step("Ask a question and read the streamed answer")
    tap("Ask", then="What's overdue?")
    tap("What's overdue?")
    wait_for("cut onboarding to three steps", contains=True, timeout=60)
    check(True, "the computer's answer arrived")
    tap("Meetings")


class Take:
    """One recording, timed from outside. The test can't see the moment the
    recorder starts or ends, only the moments around it, and those bound how
    long the file can be however slow the machine is."""

    def __init__(self):
        self.earliest_start = time.monotonic()
        tap("Record a meeting", then="Stop")
        self.latest_start = time.monotonic()

    def end(self, action):
        self.earliest_end = time.monotonic()
        action()
        self.latest_end = time.monotonic()

    def assert_audio(self, received, lost_at_most=2):
        audio = read_adts(received.path)
        least = self.earliest_end - self.latest_start - lost_at_most
        most = self.latest_end - self.earliest_start + 2
        check(audio.sample_rate == 48000 and audio.channels == 1, f"it's mono at 48 kHz ({audio})")
        check(least <= audio.seconds <= most, f"it holds {audio.seconds:.1f} s, within {least:.1f}-{most:.1f} s")


def record_and_send(host):
    step("Record, stop, and send it to the computer")
    take = Take()
    services = shell(f"dumpsys activity services {PACKAGE}")
    check("RecordingService" in services, "the recording service is running")
    time.sleep(RECORDING_SECONDS)
    take.end(lambda: tap("Stop"))
    received = host.wait_for_recordings(1)
    take.assert_audio(received)
    reported = received.recording["durationSeconds"]
    check(abs(reported - read_adts(received.path).seconds) < 3, f"the phone reported {reported:.1f} s")
    wait_for("Processing on", contains=True)
    check(True, "the phone shows the computer accepted it")


def recover_after_force_stop(host):
    step("Force-stop the app mid-recording, then reopen it")
    take = Take()
    time.sleep(RECORDING_SECONDS)
    take.end(lambda: shell(f"am force-stop {PACKAGE}"))
    time.sleep(2)
    check(not shell(f"pidof {PACKAGE}", check_result=False).strip(), "the app is gone")
    check(len(host.received()) == 1, "nothing was sent before it came back")
    launch()
    take.assert_audio(host.wait_for_recordings(2), lost_at_most=5)


def keep_while_the_computer_is_away(host):
    step("Record while the computer is away, then bring it back")
    tap("Meetings")
    host.stop()
    take = Take()
    time.sleep(5)
    take.end(lambda: tap("Stop"))
    wait_for("Waiting for", contains=True)
    check(True, "the phone says it's waiting for the computer")
    check(len(host.received()) == 2, "nothing was sent")
    host.start()
    relaunch()
    take.assert_audio(host.wait_for_recordings(3))


def sync_after_reopening():
    """Opening the app isn't enough: it skips its first sync when its library
    isn't open yet."""
    relaunch()
    go_to("Settings")
    tap("Sync now")


def assert_no_crashes():
    crashes = adb("logcat", "-d", "-b", "crash", check_result=False)
    check(f"Process: {PACKAGE}" not in crashes, "the app didn't crash")


def save_evidence(out):
    (out / "ui.txt").write_text("\n".join(f"{label} {bounds}" for label, bounds in nodes()))
    (out / "logcat.txt").write_text(adb("logcat", "-d", check_result=False, timeout=60))
    with (out / "screen.png").open("wb") as screen:
        subprocess.run(["adb", "exec-out", "screencap", "-p"], stdout=screen, check=False, timeout=30)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--host", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    shutil.rmtree(args.out, ignore_errors=True)
    args.out.mkdir(parents=True)
    host = StandInHost(args.host, args.out / "host", free_port())
    asking_host = StandInHost(args.host, args.out / "asking-host", free_port(), name="Asking Computer", asks=True)
    try:
        apk = signed(args.apk, args.out)
        asking_host.start()
        ready_the_app(apk)
        keep_a_pairing_allowed_after_cancelling(asking_host)
        asking_host.stop()
        host.start()
        ready_the_app(apk)
        open_the_scanner()
        pair_and_sync(host)
        open_every_screen()
        ask_a_question()
        record_and_send(host)
        recover_after_force_stop(host)
        keep_while_the_computer_is_away(host)
        finish_over_a_connection_that_keeps_dropping(host, sync_after_reopening)
        assert_no_crashes()
    except (Failure, ValueError, subprocess.SubprocessError) as error:
        print(f"FAILED: {error}", file=sys.stderr, flush=True)
        save_evidence(args.out)
        crashes = adb("logcat", "-d", "-b", "crash", check_result=False)
        if crashes.strip():
            print(crashes[-6000:], file=sys.stderr)
        return 1
    finally:
        asking_host.stop()
        host.stop()
    print("The Android trip passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
