import os
from contextlib import contextmanager
from pathlib import Path
import subprocess
import time


@contextmanager
def virtual_audio(home, log):
    assert str(home) == os.environ["LOKALBOT_SHADOW_BENCH"]
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    assert runtime.parent == home
    os.environ["PULSE_SERVER"] = "unix:" + str(runtime / "pulse/native")
    os.environ["PULSE_SINK"] = "shadowtest"
    os.environ["PULSE_SOURCE"] = "shadowmic"
    os.environ["PIPEWIRE_RUNTIME_DIR"] = str(runtime)
    os.environ["PIPEWIRE_REMOTE"] = "pipewire-0"
    configs = home / ".config/wireplumber"
    for folder, settings in [
        (
            "main.lua.d",
            "alsa_monitor.enabled = false\nv4l2_monitor.enabled = false\nlibcamera_monitor.enabled = false\n",
        ),
        ("bluetooth.lua.d", "bluez_monitor.enabled = false\n"),
    ]:
        (configs / folder).mkdir(parents=True, exist_ok=True)
        (configs / folder / "80-synthetic.lua").write_text(settings)
    (home / ".asoundrc").write_text('pcm.!default { type pulse device "shadowmic" }\n')
    services = []

    def pactl(*args):
        return subprocess.check_output(
            ["pactl", *args], stderr=log, text=True, timeout=5
        )

    try:
        for service in ["pipewire", "wireplumber", "pipewire-pulse"]:
            services.append(subprocess.Popen([service], stdout=log, stderr=log))
            time.sleep(0.25)
        pactl(
            "load-module",
            "module-null-sink",
            "sink_name=shadowtest",
            "channels=1",
            "rate=48000",
        )
        time.sleep(0.25)
        pactl(
            "load-module",
            "module-remap-source",
            "master=shadowtest.monitor",
            "source_name=shadowmic",
            "channels=1",
            "channel_map=mono",
        )
        time.sleep(0.35)
        pactl("set-default-source", "shadowmic")
        sources = pactl("list", "short", "sources")
        print(sources, file=log, flush=True)
        assert "shadowmic" in sources and all(
            row.split()[1] in ("shadowtest.monitor", "shadowmic")
            for row in sources.splitlines()
        )
        assert pactl("get-default-source").strip() == "shadowmic"
        yield
    finally:
        for service in reversed(services):
            service.terminate()
            service.wait(5)


def speak(name):
    subprocess.run(
        [
            "paplay",
            "--device=shadowtest",
            "--latency-msec=40",
            f"Local/ShadowControlBench/audio/{name}.wav",
        ],
        check=True,
        timeout=8,
    )


if __name__ == "__main__":
    home = Path(os.environ["LOKALBOT_SHADOW_BENCH"])
    with open(home / "audio.log", "w") as log, virtual_audio(home, log):
        listener = subprocess.Popen(
            [
                "arecord",
                "-D",
                "default",
                "-f",
                "S16_LE",
                "-c",
                "1",
                "-r",
                "16000",
                "-d",
                "3",
                "-t",
                "raw",
            ],
            stdout=subprocess.PIPE,
            stderr=log,
        )
        time.sleep(0.4)
        speak("Karen-bold")
        audio, _ = listener.communicate(timeout=8)
        import array

        print(
            "Synthetic audio check", len(audio), max(array.array("h", audio), default=0)
        )
        assert len(audio) > 0 and max(array.array("h", audio)) > 500
