import os
import re
import subprocess
import time
from pathlib import Path

VOICES = ("slt", "rms")
COMMANDS = {
    "manager": "Who is the project manager?",
    "delivery": "What is the new delivery day?",
    "quantity": "How many more boxes do we need to reach the target?",
    "quote": "Which supplier has the lower price?",
    "brief": "Write a summary of who is in charge and when the project is due.",
    "live-answer": "Insert that.",
    "live-approve": "Insert the draft.",
    "live-next": "Next page.",
    "stop": "Stop listening.",
}


def audio():
    folder = Path("Local/ShadowControlBench/audio")
    folder.mkdir(parents=True, exist_ok=True)
    for voice in VOICES:
        for key, words in COMMANDS.items():
            path = folder / f"flite-{voice}-{key}.wav"
            if path.exists():
                continue
            subprocess.run(
                [
                    "ffmpeg",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-n",
                    "-f",
                    "lavfi",
                    "-i",
                    f"flite=text='{words}':voice={voice}",
                    "-ar",
                    "16000",
                    "-ac",
                    "1",
                    "-codec:a",
                    "pcm_s16le",
                    "-fflags",
                    "+bitexact",
                    "-flags:a",
                    "+bitexact",
                    str(path),
                ],
                check=True,
                timeout=10,
            )


CASES = (
    ("Maya", "James", "Friday", "Monday", 40, 23, "Oak", "Pine", 85, 93),
    ("Henry", "Grace", "Monday", "Friday", 60, 47, "Stone", "Lake", 55, 42),
    ("Daniel", "Ellie", "Thursday", "Tuesday", 70, 51, "Peak", "Bridge", 61, 67),
    ("Rosa", "Lucas", "Tuesday", "Thursday", 50, 36, "Summer", "Winter", 87, 82),
    ("James", "Maya", "Saturday", "Sunday", 65, 54, "Pine", "Oak", 94, 73),
    ("Grace", "Henry", "Wednesday", "Friday", 80, 62, "Lake", "Stone", 70, 84),
    ("Ellie", "Daniel", "Sunday", "Saturday", 72, 56, "Bridge", "Peak", 98, 85),
    ("Lucas", "Rosa", "Friday", "Wednesday", 90, 78, "Winter", "Summer", 55, 59),
)
NUMBERS = [
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
]


def scenario(index):
    owner, backup, day, old, total, received, first, second, a, b = CASES[index]

    def pair(left, right, bit):
        return "     ".join([right, left] if index & bit else [left, right])

    document = [
        "Warehouse launch",
        pair(f"Project manager: {owner}", f"Backup: {backup}", 1),
        pair(f"Old delivery day: {old}", f"New delivery day: {day}", 2),
        pair(f"Target: {total} boxes", f"Received: {received} boxes", 4),
        f"Supplier quotes: {first} {a} USD or {second} {b} USD",
        "Summary: ",
    ]
    price = first if a < b else second
    amount = total - received

    def primary(text, choices, correct):
        mentions = re.findall(
            r"\b(?:" + "|".join(choices) + r")\b", text, re.IGNORECASE
        )
        return bool(mentions) and mentions[0].casefold() == correct.casefold()

    def summary(text):
        return primary(text, [owner, backup], owner) and primary(text, [old, day], day)

    tasks = [
        ("manager", owner, lambda text: primary(text, [owner, backup], owner)),
        ("delivery", day, lambda text: primary(text, [old, day], day)),
        (
            "quantity",
            amount,
            lambda text: bool(
                re.search(
                    rf"\b(?:{amount}|{NUMBERS[amount - 11]})\b", text, re.IGNORECASE
                )
            ),
        ),
        ("quote", price, lambda text: primary(text, [first, second], price)),
        ("brief", [owner, day], summary),
    ]
    return document, tasks


def exercise_writer(app, keys, record):
    from comparison import Comparison, answered
    from desktop import active, active_frame, text_value, tree, until, writer, x
    from live import Monitor, geometry

    i = int(os.environ["SHADOW_VARIANT"])
    assert 0 <= i < len(CASES)
    lines, tasks = scenario(i)
    writer()
    if geometry(x("getactivewindow"))[2] < 1250:
        x("key", "alt+F10")
        time.sleep(0.6)
    for index, line in enumerate(lines):
        if index:
            x("key", "Return")
        x("type", "--delay", "5", line)
    time.sleep(0.55)
    document = next(
        n for n in tree(active_frame("soffice")) if n.get_role_name() == "document text"
    )
    assert document.get_child_count() == len(lines)
    fields = [document.get_child_at_index(index) for index in range(len(lines))]

    def visible_text():
        return [" ".join(text_value(p).split()) for p in fields]

    original = until(
        visible_text,
        lambda content: content == [" ".join(line.split()) for line in lines],
    )
    field = fields[-1]
    before = text_value(field)
    with Monitor().open() as microphone:
        test = Comparison(keys, microphone, record)
        test.app = app
        test.voice = "flite-" + VOICES[(i // 2) % 2]
        test.expected_model = os.environ["SHADOW_LIVE_MODEL"]
        test.begin()
        for name, expected, check in tasks:
            ready = test.ask(name, name, expected, check)
            assert visible_text() == original and active().endswith(
                "LibreOffice Writer"
            )
            time.sleep(0.32)
        began = test.started
        if ready:
            test.play("live-answer")
            painted, review = test.wait_for(
                lambda s: answered(s, True) or "show bold" in s, limit=8
            )
            test.finish("live-answer", painted, visible_text() == original)
            ready = answered(review, True)
            if ready:
                test.pages(review, True)
        if ready:
            test.insert(field, before, began, "brief", check, "LibreOffice Writer")
        else:
            test.record("workflow", "brief", None, False, voice=test.voice)
        assert visible_text()[:-1] == original[:-1]
        test.stop()


if __name__ == "__main__":
    audio()
