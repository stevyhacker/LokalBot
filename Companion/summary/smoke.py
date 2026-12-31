import ctypes as c
import hashlib
import sys
import time
from pathlib import Path

lib = c.CDLL("Vendor/phone-summary/build/host/liblb_summary.so")
Cancel = c.CFUNCTYPE(c.c_int32)


def api(name, result, *arguments):
    fn = getattr(lib, "lb_" + name)
    fn.restype = result
    fn.argtypes = arguments
    return fn


run = api("summary_run", c.c_void_p, c.c_char_p, c.c_char_p, Cancel)
cleanup = api("cleanup_run", c.c_void_p, c.c_char_p, c.c_char_p, Cancel)
count = api("draft_count", c.c_int32, c.c_void_p)
source = api("draft_source", c.c_char_p, c.c_void_p, c.c_int32)
summary = api("draft_text", c.c_char_p, c.c_void_p, c.c_int32)
free = api("draft_free", None, c.c_void_p)
model = Path(sys.argv[1])
assert model.stat().st_size == api("summary_size", c.c_int64)()
with model.open("rb") as stream:
    assert hashlib.file_digest(stream, "sha256").hexdigest() == api("summary_digest", c.c_char_p)().decode()

path = bytes(model)
keep_going = Cancel(lambda: 0)
assert not run(path, b"", keep_going)
assert not run(b"no-model", b"hello", keep_going)
assert not run(path, b"hello", Cancel(lambda: 1))
polls = iter([0, 0, 0, 0, 1])
assert not run(path, b"This run is cancelled during generation.", Cancel(lambda: next(polls, 1)))


def check(text, multiple=False):
    start = time.monotonic()
    result = run(path, text.encode(), keep_going)
    assert result
    try:
        n = count(result)
        assert (n > 1 if multiple else n == 1), n
        assert not source(result, n) and not summary(result, -1)
        assert "".join(source(result, i).decode() for i in range(n)) == text
        notes = []
        for index in range(n):
            note = summary(result, index).decode().strip()
            assert note and "<think>" not in note and "<|im_" not in note
            notes.append(note)
            print(note, flush=True)
        print(f"{n} passage(s) in {time.monotonic() - start:.1f}s", flush=True)
        return "\n".join(notes).lower()
    finally:
        free(result)


sentence = b"um please send the report to Maria on Friday at 3 pm"
assert not cleanup(path, sentence, Cancel(lambda: 1))
assert not cleanup(path, b"Friday " * 1000, keep_going)
edited = cleanup(path, sentence, keep_going)
assert edited
try:
    assert count(edited) == 1
    assert source(edited, 0) == sentence
    cleaned = summary(edited, 0).decode().strip()
    print("Dictation:", cleaned, flush=True)
    assert all(word in cleaned.lower() for word in ("maria", "friday", "3")), cleaned
    assert not cleaned.lower().startswith("um "), cleaned
finally:
    free(edited)

meeting = (
    "Let's freeze the plan for the mobile release. We had penciled in Monday for both platforms. "
    "Ana was going to send the report on Friday.\n"
    "Promjena plana. Android objavljujemo u četvrtak. Za iOS još čekamo odobrenje i nemamo datum. "
    "Izvještaj će poslati Marko u srijedu, a ne Ana u petak.\n"
    "Right. Ana will test the microphone on two phones by Tuesday. We also discussed a paid plan. "
    "Is the price final?\nNe, o cijeni još nismo odlučili."
)
release = check(meeting)
assert all(word in release for word in ["thursday", "marko", "wednesday", "ana", "tuesday"]), release
pilot = check("The team approved a pilot at twelve schools. Priya will send the setup guide by Tuesday.")
assert "priya" in pilot and "tuesday" in pilot
english = "The next meeting is on Friday morning, please bring a notebook and a pencil so we can write down the questions."
spanish = "La próxima reunión será el viernes por la mañana. Por favor, trae un cuaderno y un lápiz para escribir las preguntas."
french = "La prochaine réunion aura lieu vendredi matin. Apporter un cahier et un crayon pour noter les questions."
reminder = check("\n".join([english, spanish, french, spanish, english]))
assert all(word in reminder for word in ["friday", "notebook", "pencil"]), reminder
assert not any(word in reminder for word in ["summaries", "superseded", "deadlines", "translations"]), reminder
if "--long" in sys.argv:
    check("\n".join(f"Item {i}. Željka checked room {i} and recorded no errors." for i in range(210)), multiple=True)
