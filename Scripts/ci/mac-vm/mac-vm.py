#!/usr/bin/env python3
"""Run some of the repository's Mac CI jobs in a throwaway VM on this Mac.

    mac-vm.py setup --home FOLDER    build the VM every job starts from (once, and after a pin changes)
    mac-vm.py start                  take jobs until stopped, or until two hours pass without one
    mac-vm.py status                 what the VM is doing
    mac-vm.py stop [--now]           finish the current job, then stop; --now cuts it off

See Scripts/ci/mac-vm/README.md.
"""

from __future__ import annotations

import argparse
import contextlib
import datetime
import fcntl
import json
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from pathlib import Path

import vm_network

ROOT = Path(__file__).resolve().parents[3]
GUEST_SOURCE = Path(__file__).resolve().parent / "guest"
GUEST = "/usr/local/lokalbot-ci"
CONFIG = Path.home() / "Library/Application Support/LokalBot CI VM/home"

REPOSITORY = "stevyhacker/LokalBot"
LABEL = "lokalbot-mac"
UI_LABEL = "lokalbot-mac-ui"
UI_DISPLAY = "1920x1080"
IMAGE = ("ghcr.io/cirruslabs/macos-tahoe-xcode"
         "@sha256:e329b2ea9634c3e72e20b0c3e5a75b8591de899638c4720a466a0fb55dec5b71")
PINS = {
    "XCODE_VERSION": "26.4.1",
    "RUNNER_VERSION": "2.339.1",
    "RUNNER_SHA256": "7858ee3f0b31047857e4d2a5ab1858ac57dc585152033cc3c806434376826962",
    "RUSTUP_VERSION": "1.29.3",
    "RUSTUP_SHA256": "63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f",
}
CPUS = 8
MEMORY_MB = 16384
GOLDEN = "lokalbot-ci"
IDLE_LIMIT = 2 * 60 * 60
MINIMUM_FREE_GB = 40
MAX_FAILURES = 3


class Failure(Exception):
    pass


class DriveGone(Failure):
    pass


def log(message):
    print(f"{datetime.datetime.now():%Y-%m-%d %H:%M:%S}  {message}", flush=True)


def run_arguments(name, network):
    return ["run", name, "--no-graphics", "--no-audio", "--no-clipboard", "--no-usb-accessories", f"--net-fd={network}"]


def runner_request(name, ui_ready=False):
    labels = ["self-hosted", "macOS", "ARM64", LABEL]
    if ui_ready:
        labels.append(UI_LABEL)
    return {"name": name, "runner_group_id": 1, "labels": labels,
            "work_folder": "../work"}


def on_mains(battery_report):
    return "'AC Power'" in battery_report


def waiting_jobs(runs, jobs_of):
    return [(job["name"], run["html_url"]) for run in runs for job in jobs_of(run["id"])
            if job["status"] == "queued" and LABEL in job["labels"]]


class GitHub:
    def __init__(self, repository=REPOSITORY):
        self.base = f"repos/{repository}"

    def call(self, method, path, body=None):
        command = ["gh", "api", "--method", method, f"{self.base}/{path}"]
        if body is not None:
            command += ["--input", "-"]
        return subprocess.run(command, input=json.dumps(body) if body is not None else None,
                              capture_output=True, text=True, timeout=60)

    def get(self, path):
        done = self.call("GET", path)
        if done.returncode:
            raise Failure(f"GitHub refused {path}: {done.stderr.strip()}")
        return json.loads(done.stdout)

    def register(self, name, ui_ready=False):
        done = self.call("POST", "actions/runners/generate-jitconfig", runner_request(name, ui_ready))
        if done.returncode:
            raise Failure(f"GitHub did not register the runner: {done.stderr.strip()}")
        answer = json.loads(done.stdout)
        return answer["runner"]["id"], answer["encoded_jit_config"]

    def remove(self, runner):
        """True once GitHub can no longer give this runner a job, False while it has one."""
        done = self.call("DELETE", f"actions/runners/{runner}")
        if done.returncode == 0 or "HTTP 404" in done.stderr:
            return True
        if "HTTP 422" in done.stderr:
            return False
        raise Failure(f"GitHub did not remove the runner: {done.stderr.strip()}")

    def waiting(self):
        return waiting_jobs(self.get("actions/runs?status=queued&per_page=50")["workflow_runs"]
                            + self.get("actions/runs?status=in_progress&per_page=50")["workflow_runs"],
                            lambda run: self.get(f"actions/runs/{run}/jobs?per_page=100")["jobs"])


class Tart:
    def __init__(self, home):
        self.home = home
        self.environment = dict(os.environ, TART_HOME=str(home / "tart"), TART_NO_AUTO_PRUNE="1")

    def command(self, *arguments, **options):
        return subprocess.run(["tart", *arguments], env=self.environment, **options)

    def check(self, *arguments, **options):
        done = self.command(*arguments, capture_output=True, text=True, **options)
        if done.returncode:
            raise Failure(f"tart {arguments[0]} failed: {done.stderr.strip() or done.stdout.strip()}")
        return done.stdout

    def names(self):
        return {vm["Name"] for vm in json.loads(self.check("list", "--source", "local", "--format", "json"))}

    def boot(self, name, output):
        try:
            network = vm_network.Network(vm_network.install(self.home / "bin"), output)
        except (vm_network.NetworkFailure, subprocess.CalledProcessError) as error:
            raise Failure(str(error)) from None
        try:
            descriptor = network.machine.fileno()
            process = subprocess.Popen(["tart", *run_arguments(name, descriptor)], env=self.environment, pass_fds=(descriptor,),
                                       stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
        except BaseException:
            network.close()
            raise
        network.follow(process)
        return process

    def wait_for_guest(self, name, process, seconds=300):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise Failure(f"The VM stopped while starting (exit {process.returncode})")
            try:
                if self.command("exec", name, "/usr/bin/true", capture_output=True, timeout=15).returncode == 0:
                    return
            except subprocess.TimeoutExpired:
                pass
            time.sleep(3)
        raise Failure(f"The VM did not answer within {seconds} seconds")

    def shut_down(self, name, process):
        self.command("stop", name, "--timeout", "20", capture_output=True)
        try:
            process.wait(timeout=40)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()

    def discard(self, name):
        if name in self.names():
            self.check("delete", name)


def saved_home(chosen=None):
    if chosen:
        return Path(chosen).expanduser().resolve()
    if not CONFIG.is_file():
        raise Failure("The VM isn't set up yet: run mac-vm.py setup --home FOLDER")
    home = Path(CONFIG.read_text().strip())
    if not home.is_dir():
        raise Failure(f"{home} isn't there. Is the drive connected?")
    return home


def guest_probes():
    """Addresses this Mac reaches on its own networks, which a job must not."""
    addresses = [str(vm_network.public_address())]
    route = subprocess.run(["route", "-n", "get", "default"], capture_output=True, text=True).stdout
    if match := re.search(r"gateway: (\d+\.\d+\.\d+\.\d+)", route):
        addresses.append(match[1])
    tries = {f"{address}:{port}": subprocess.Popen(["nc", "-z", "-G", "2", address, str(port)],
                                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
             for address in addresses for port in (53, 80, 443)}
    return [target for target, attempt in tries.items() if attempt.wait() == 0]


def require_space(home):
    free = shutil.disk_usage(home).free / 1000 ** 3
    if free < MINIMUM_FREE_GB:
        raise Failure(f"Only {free:.0f} GB free on the VM's drive; a job needs {MINIMUM_FREE_GB} GB")


def setup(home, image):
    for tool in ("tart", "gh"):
        if not shutil.which(tool):
            raise Failure(f"{tool} isn't installed (brew install {'openai/tools/tart' if tool == 'tart' else tool})")
    (home / "logs").mkdir(parents=True, exist_ok=True)
    (home / "tart").mkdir(exist_ok=True)
    subprocess.run(["tmutil", "addexclusion", str(home)], capture_output=True)
    tart = Tart(home)
    building = f"{GOLDEN}-building"
    with hold(home):
        tart.discard(building)
        log("Copying the pinned image (the first time, it downloads about 70 GB)")
        if tart.command("clone", image, building, "--concurrency", "8").returncode:
            raise Failure("tart could not copy the image")
        tart.check("set", building, "--cpu", str(CPUS), "--memory", str(MEMORY_MB))
        with open(home / "logs/setup.log", "a") as output:
            log("Setting up the VM")
            process = tart.boot(building, output)
            try:
                tart.wait_for_guest(building, process)
                provision(tart, building)
            finally:
                tart.shut_down(building, process)
            log("Restarting it as the account jobs use")
            process = tart.boot(building, output)
            try:
                tart.wait_for_guest(building, process)
                isolate(tart, building)
                isolate(tart, building, "--without-packet-filter")
                guest(tart, building, f"{GUEST}/run-as-runner.sh", f"{GUEST}/warm-up.sh")
            finally:
                tart.shut_down(building, process)
        tart.discard(GOLDEN)
        tart.check("rename", building, GOLDEN)
    CONFIG.parent.mkdir(parents=True, exist_ok=True)
    CONFIG.write_text(f"{home}\n")
    log("Ready. Start it with: mac-vm.py start")


def provision(tart, name):
    with tempfile.TemporaryFile() as bundle:
        with tarfile.open(fileobj=bundle, mode="w") as archive:
            for path in sorted(GUEST_SOURCE.iterdir()):
                archive.add(path, arcname=path.name)
            archive.add(ROOT / "LinuxWindows/rust-toolchain.toml", arcname="rust-toolchain.toml")
        bundle.seek(0)
        unpack = f"mkdir -p {GUEST} && tar xf - -C {GUEST}"
        if tart.command("exec", "-i", name, "sudo", "/bin/bash", "-c", unpack, stdin=bundle).returncode:
            raise Failure("The VM did not accept its scripts")
    pins = [f"{key}={value}" for key, value in PINS.items()]
    guest(tart, name, "sudo", "env", *pins, f"{GUEST}/provision.sh")


def guest(tart, name, *command):
    if tart.command("exec", name, *command, stdin=subprocess.DEVNULL).returncode:
        raise Failure(f"{command[-1]} failed inside the VM")


def isolate(tart, name, *options):
    try:
        probes = guest_probes()
    except vm_network.NetworkFailure as error:
        raise Failure(str(error)) from None
    guest(tart, name, f"{GUEST}/check-isolation.sh", *options, *probes)


def ui_ready(tart, name):
    try:
        probe = Path(__file__).with_name("check-ui.py").read_text()
        result = tart.check("exec", name, f"{GUEST}/run-as-runner.sh", "python3", "-c", probe, UI_DISPLAY, timeout=15)
    except (Failure, OSError, subprocess.TimeoutExpired) as error:
        log(f"UI jobs stay on GitHub: {error}")
        return False
    log(result.strip())
    return True


class hold:
    def __init__(self, home):
        self.path = home / "lock"

    def __enter__(self):
        self.file = open(self.path, "a+")
        try:
            fcntl.flock(self.file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            self.file.close()
            raise Failure("The VM is already in use on this Mac (mac-vm.py status)") from None
        self.file.seek(0)
        self.file.truncate()
        self.file.write(str(os.getpid()))
        self.file.flush()

    def __exit__(self, *_):
        self.file.close()


def holder(home):
    try:
        with open(home / "lock") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return None
            except BlockingIOError:
                return int(file.read() or 0)
    except FileNotFoundError:
        return None


class Service:
    def __init__(self, home, tart=None, github=None, idle_limit=IDLE_LIMIT, clock=time.monotonic, sleep=time.sleep):
        self.home = home
        self.tart = tart or Tart(home)
        self.github = github or GitHub()
        self.idle_limit = idle_limit
        self.clock = clock
        self.sleep = sleep
        self.last_work = clock()

    @property
    def stopping(self):
        return (self.home / "stop").exists()

    @property
    def idle(self):
        return self.clock() - self.last_work > self.idle_limit

    def drive_is_there(self):
        return (self.home / "lock").exists()

    def mains(self):
        return on_mains(subprocess.run(["pmset", "-g", "batt"], capture_output=True, text=True).stdout)

    def state(self, text):
        (self.home / "state").write_text(f"{text}\n")
        log(text)

    def serve(self):
        failures = 0
        for name in self.tart.names():
            if name.startswith("job-"):
                self.tart.discard(name)
        while not self.stopping and not self.idle:
            if not self.mains():
                self.state("Paused: on battery")
                while not self.mains() and not self.stopping and not self.idle:
                    self.sleep(30)
                continue
            try:
                self.one_job()
                failures = 0
            except (Failure, OSError, subprocess.TimeoutExpired) as error:
                if not self.drive_is_there():
                    log("Stopped: the VM's drive was disconnected")
                    return 1
                failures += 1
                log(f"Failed ({failures} of {MAX_FAILURES}): {error}")
                if failures == MAX_FAILURES:
                    self.state("Stopped after repeated failures; see the log")
                    return 1
                self.sleep(30 * failures)
        self.state("Stopped: no job for a while" if self.idle and not self.stopping else "Stopped")
        return 0

    def one_job(self):
        require_space(self.home)
        name = f"job-{datetime.datetime.now():%Y%m%d-%H%M%S}"
        runner = None
        self.state("Starting a fresh VM")
        self.tart.check("clone", GOLDEN, name)
        output = open(self.home / "logs/vm.log", "a")
        try:
            self.tart.check("set", name, "--display", UI_DISPLAY, "--no-display-refit")
            process = self.tart.boot(name, output)
        except Failure:
            self.tart.discard(name)
            output.close()
            raise
        try:
            self.tart.wait_for_guest(name, process)
            isolate(self.tart, name)
            runner, configuration = self.github.register(f"{LABEL}-{name[4:]}", ui_ready(self.tart, name))
            job = subprocess.Popen(["tart", "exec", "-i", name, f"{GUEST}/run-job.sh"], env=self.tart.environment,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            job.stdin.write(configuration + "\n")
            job.stdin.close()
            self.state("Waiting for a job")
            self.follow(job, process, runner)
        finally:
            if runner is not None:
                try:
                    self.github.remove(runner)
                except Failure as error:
                    log(str(error))
            if self.drive_is_there():
                self.tart.shut_down(name, process)
                self.tart.discard(name)
            else:
                process.kill()
            with contextlib.suppress(OSError):
                output.close()

    def follow(self, job, process, runner):
        lines = queue.SimpleQueue()
        threading.Thread(target=lambda: [lines.put(line.rstrip()) for line in job.stdout], daemon=True).start()
        working = False
        while True:
            ended = job.poll() is not None
            while not lines.empty():
                line = lines.get()
                log(f"runner: {line}")
                if match := re.search(r"Running job: (.+)", line):
                    working = True
                    self.state(f"Running: {match[1]}")
            if working:
                self.last_work = self.clock()
            if ended:
                return
            if not self.drive_is_there():
                job.terminate()
                raise DriveGone("The VM's drive was disconnected")
            if process.poll() is not None:
                raise Failure("The VM stopped while it was waiting for a job or running one")
            if not working and (self.stopping or self.idle or not self.mains()) and self.github.remove(runner):
                job.terminate()
                return
            self.sleep(5)


def serve(home, idle_limit):
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    with hold(home):
        (home / "stop").unlink(missing_ok=True)
        subprocess.Popen(["caffeinate", "-i", "-w", str(os.getpid())])
        return Service(home, idle_limit=idle_limit).serve()


def start(home, idle_limit):
    if holder(home):
        raise Failure("It's already running (mac-vm.py status)")
    if GOLDEN not in Tart(home).names():
        raise Failure("The VM isn't set up yet: run mac-vm.py setup --home FOLDER")
    if not on_mains(subprocess.run(["pmset", "-g", "batt"], capture_output=True, text=True).stdout):
        raise Failure("This Mac is on battery; plug it in first")
    journal = home / "logs/service.log"
    with open(journal, "a") as output:
        subprocess.Popen([sys.executable, str(Path(__file__).resolve()), "serve", "--home", str(home),
                          "--idle-minutes", str(idle_limit // 60)],
                         stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, start_new_session=True)
    print(f"Started. New CI runs use this Mac once the VM is up, in about a minute.\nLog: {journal}")
    return 0


def status(home):
    process = holder(home)
    state = home / "state"
    print(state.read_text().strip() if process and state.is_file() else "Not running")
    warn_about_waiting(GitHub())
    return 0


def warn_about_waiting(github):
    for job, url in github.waiting():
        print(f"Waiting for this Mac: {job}\n  {url}")


def stop(home, now):
    process = holder(home)
    if not process:
        print("Not running")
    elif now:
        os.kill(process, signal.SIGTERM)
        while holder(home):
            time.sleep(1)
        print("Stopped")
    else:
        (home / "stop").touch()
        print("Stopping. A job that is already running finishes first.")
        while holder(home):
            time.sleep(2)
        print("Stopped")
    waiting = GitHub().waiting()
    for job, url in waiting:
        print(f"Still waiting for this Mac: {job}\n  {url}")
    if waiting:
        print("Cancel those runs and use Re-run all jobs, and GitHub's runners take them.")
    return 0


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("setup", "start", "status", "stop", "serve"):
        command = commands.add_parser(name)
        command.add_argument("--home", help="the folder that holds the VM")
        if name == "setup":
            command.add_argument("--image", default=IMAGE)
        if name in ("start", "serve"):
            command.add_argument("--idle-minutes", type=int, default=IDLE_LIMIT // 60)
        if name == "stop":
            command.add_argument("--now", action="store_true")
    options = parser.parse_args(arguments)
    if options.command == "setup":
        if not options.home and not CONFIG.is_file():
            raise Failure("Say where the VM goes: mac-vm.py setup --home FOLDER")
        return setup(saved_home(options.home), options.image)
    home = saved_home(options.home)
    if options.command == "start":
        return start(home, options.idle_minutes * 60)
    if options.command == "serve":
        return serve(home, options.idle_minutes * 60)
    if options.command == "stop":
        return stop(home, options.now)
    return status(home)


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Failure as error:
        print(error, file=sys.stderr)
        sys.exit(1)
