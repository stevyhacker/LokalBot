import array
import contextlib
import os
import subprocess
import sys
from threading import Lock, Thread
import time

from desktop import home, log


def elapsed(start, end):
    return round((end - start) / 1_000_000, 3)


class Monitor:
    def __init__(self):
        self.lock = Lock()
        self.first = None
        self.last = None
        self.last_packet = None
        self.gap = 0
        self.packets = 0
        self.last_sample = 0
        self.first_sample = 0
        self.active = False

    def listen(self):
        while packet := self.pcm.stdout.read(320):
            tick = time.perf_counter_ns()
            samples = array.array("h", packet)
            with self.lock:
                self.packets += 1
                if self.active:
                    if self.last_packet is not None:
                        self.gap = max(self.gap, tick - self.last_packet)
                    indices = [i for i, v in enumerate(samples) if abs(v) >= 328]
                    if indices:
                        if self.first is None:
                            self.first = tick - (160 - indices[0]) * 62500
                            self.first_sample = self.packets * 160 + indices[0]
                        self.last = tick - (159 - indices[-1]) * 62500
                        self.last_sample = self.packets * 160 + indices[-1]
                self.last_packet = tick

    @contextlib.contextmanager
    def open(self):
        assert str(home) == os.environ["LOKALBOT_SHADOW_BENCH"]
        assert sys.byteorder == "little"
        self.pcm = subprocess.Popen(
            [
                "parec",
                "--device=shadowmic",
                "--raw",
                "--rate=16000",
                "--channels=1",
                "--format=s16le",
                "--latency-msec=10",
            ],
            stdout=subprocess.PIPE,
            stderr=log,
        )
        thread = Thread(target=self.listen, daemon=True)
        thread.start()
        try:
            deadline = time.monotonic() + 5
            while self.packets < 20 and time.monotonic() < deadline:
                time.sleep(0.02)
            assert self.packets >= 20
            yield self
        finally:
            self.pcm.terminate()
            self.pcm.wait(timeout=4)
            thread.join(timeout=2)
            self.pcm.stdout.close()
            assert not thread.is_alive()

    def play(self, clip):
        with self.lock:
            self.first = self.last = None
            self.gap = 0
            self.active = True
        self.request = time.perf_counter_ns()
        self.playback = subprocess.Popen(
            [
                "paplay",
                "--device=shadowtest",
                "--latency-msec=40",
                f"Local/ShadowControlBench/audio/{clip}.wav",
            ],
            stdout=log,
            stderr=log,
        )

    def stop(self, visible):
        assert self.playback.wait(timeout=8) == 0
        with self.lock:
            self.active = False
            assert self.first and self.last and self.first < self.last <= visible
            duration = elapsed(self.first, self.last)
            return dict(
                player_to_onset_ms=elapsed(self.request, self.first),
                voiced_ms=duration,
                voice_to_paint_ms=elapsed(self.first, visible),
                end_to_paint_ms=elapsed(self.last, visible),
                max_monitor_gap_ms=round(self.gap / 1e6, 3),
                duration_error_ms=round(
                    duration - (self.last_sample - self.first_sample + 1) / 16, 3
                ),
            )
