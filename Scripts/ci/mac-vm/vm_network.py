"""The VM's only way out: a filter on this Mac in front of a user-space network.

The VM's network card is one end of a socket pair instead of a connection to the
Mac's network. Every frame it sends passes Rules here, outside the VM, and what is
allowed goes to gvproxy, which opens the connection as an ordinary program.
"""

from __future__ import annotations

import contextlib
import errno
import hashlib
import ipaddress
import json
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

GVPROXY_VERSION = "0.9.1"
GVPROXY_SHA256 = "25d14c07b1aa04a99ceca014be7fb723be045a8884320b59e5b14dbe58e1eff3"
GVPROXY_URL = f"https://github.com/containers/gvisor-tap-vsock/releases/download/v{GVPROXY_VERSION}/gvproxy-darwin"

GATEWAY = "192.168.127.1"
CONFIGURATION = {
    "stack": {
        "subnet": "192.168.127.0/24",
        "gatewayIP": GATEWAY,
        "deviceIP": "192.168.127.2",
        "hostIP": "192.168.127.254",
        "nat": {"192.168.127.254": "192.0.2.1"},
    },
}
SANDBOX = """(version 1)
(deny default)
(import "system.sb")
(allow sysctl-read)
(allow process-exec file-read* (literal "{program}"))
(allow file-read* file-write* (subpath "{folder}"))
(allow network* (local unix-socket (subpath "{folder}")) (remote unix-socket (subpath "{folder}")))
(allow network-outbound (remote ip "*:*"))
(deny network-outbound (remote ip "localhost:*"))
"""

ARP = b"\x08\x06"
IPV4 = b"\x08\x00"
PLAIN_HEADER = 0x45
TCP = 6
UDP = 17
DHCP_SERVER = b"\x00\x43"
DHCP_ADDRESSES = (ipaddress.IPv4Address("255.255.255.255").packed, ipaddress.IPv4Address(GATEWAY).packed)
LARGEST_FRAME = 65536
REMEMBERED_ADDRESSES = 65536
REFRESH_SECONDS = 300


class NetworkFailure(Exception):
    pass


class Rules:
    """What the VM may send: TCP and UDP to public addresses that aren't this Mac's own network."""

    def __init__(self, here=()):
        self.here = tuple(here)
        self.known = {}

    def replace(self, here):
        if tuple(here) != self.here:
            self.here, self.known = tuple(here), {}

    def public(self, packed):
        known = self.known
        answer = known.get(packed)
        if answer is None:
            address = ipaddress.IPv4Address(packed)
            answer = (address.is_global and not address.is_multicast
                      and not any(address in network for network in self.here))
            if len(known) >= REMEMBERED_ADDRESSES:
                known.clear()
            known[packed] = answer
        return answer

    def allow(self, frame):
        kind = frame[12:14]
        if kind == ARP:
            return True
        if kind != IPV4 or len(frame) < 38 or frame[14] != PLAIN_HEADER:
            return False
        protocol, target = frame[23], bytes(frame[30:34])
        if protocol != TCP and protocol != UDP:
            return False
        if self.public(target):
            return True
        first_fragment = not (frame[20] & 0x1F or frame[21])
        return protocol == UDP and first_fragment and target in DHCP_ADDRESSES and frame[36:38] == DHCP_SERVER


def own_networks(ifconfig):
    return [ipaddress.ip_network(f"{address}/{int(mask, 16).bit_count()}", strict=False)
            for address, mask in re.findall(r"\binet (\d+\.\d+\.\d+\.\d+) (?:--> \S+ )?netmask 0x([0-9a-f]{8})", ifconfig)]


def public_address():
    """This network's address on the internet: home routers answer on it from inside, admin page included."""
    for question in (["myip.opendns.com", "@208.67.222.222"], ["TXT", "o-o.myaddr.l.google.com", "@216.239.32.10"]):
        done = subprocess.run(["dig", "-4", "+short", "+time=3", "+tries=2", *question], capture_output=True, text=True)
        for word in done.stdout.replace('"', "").split():
            with contextlib.suppress(ValueError):
                return ipaddress.IPv4Address(word)
    raise NetworkFailure("Couldn't find this network's public address, which the VM must not reach")


def here():
    interfaces = subprocess.run(["ifconfig"], capture_output=True, text=True).stdout
    return [*own_networks(interfaces), ipaddress.ip_network(public_address())]


def install(folder):
    """The pinned gvproxy, downloaded into the VM's folder once."""
    folder.mkdir(parents=True, exist_ok=True)
    program = folder / f"gvproxy-{GVPROXY_VERSION}"
    if not program.is_file():
        download = program.with_suffix(".part")
        subprocess.run(["curl", "--proto", "=https", "--tlsv1.2", "-fsSL", "-o", str(download), GVPROXY_URL], check=True)
        verify(download)
        download.chmod(0o755)
        download.rename(program)
    return program


def verify(program):
    with open(program, "rb") as file:
        if hashlib.file_digest(file, "sha256").hexdigest() != GVPROXY_SHA256:
            raise NetworkFailure(f"{program} isn't the pinned gvproxy")


def pair():
    ends = socket.socketpair(socket.AF_UNIX, socket.SOCK_DGRAM)
    for end in ends:
        enlarge(end)
    return ends


def enlarge(end):
    end.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 1024 * 1024)
    end.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 * 1024 * 1024)


def deliver(end, frame):
    """Hand a frame over, waiting briefly for a full buffer; a frame that still doesn't fit is lost, as on any network."""
    for _ in range(100):
        try:
            end.send(frame)
            return
        except OSError as error:
            if error.errno not in (errno.ENOBUFS, errno.EAGAIN):
                raise
            time.sleep(0.0002)


class Network:
    def __init__(self, program, output, rules=None):
        verify(program)
        self.rules = rules or Rules(here())
        self.closed = threading.Event()
        self.folder = Path(tempfile.mkdtemp(prefix="lokalbot-vm-")).resolve()
        self.proxy = None
        self.sockets = []
        try:
            self.outside = self.connect(program.resolve(), output)
            self.inside, self.machine = pair()
            self.sockets += [self.inside, self.machine]
        except BaseException:
            self.close()
            raise
        self.threads = [threading.Thread(target=target, daemon=True) for target in (self.leaving, self.arriving, self.refresh)]
        for thread in self.threads:
            thread.start()

    def connect(self, program, output):
        listening, mine = self.folder / "proxy", self.folder / "vm"
        configuration = self.folder / "configuration"
        configuration.write_text(json.dumps(CONFIGURATION | {"interfaces": {"vfkit": f"unixgram://{listening}"}}))
        self.proxy = subprocess.Popen(
            ["sandbox-exec", "-p", SANDBOX.format(program=program, folder=self.folder), str(program), "-config", str(configuration)],
            stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT, cwd="/", env={}, start_new_session=True)
        end = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
        self.sockets.append(end)
        enlarge(end)
        end.bind(str(mine))
        for _ in range(100):
            if self.proxy.poll() is not None:
                break
            with contextlib.suppress(OSError):
                end.connect(str(listening))
                return end
            time.sleep(0.1)
        raise NetworkFailure("The VM's network did not start; see vm.log")

    def follow(self, process):
        """Tart holds the VM's end now, so drop ours and end the network with Tart."""
        self.machine.close()
        threading.Thread(target=lambda: (process.wait(), self.close()), daemon=True).start()

    def leaving(self):
        receive, allow, outside = self.inside.recv, self.rules.allow, self.outside
        with contextlib.suppress(OSError):
            while frame := receive(LARGEST_FRAME):
                if allow(frame):
                    deliver(outside, frame)
        self.close()

    def arriving(self):
        receive, inside = self.outside.recv, self.inside
        with contextlib.suppress(OSError):
            while frame := receive(LARGEST_FRAME):
                deliver(inside, frame)
        self.close()

    def refresh(self):
        while not self.closed.wait(REFRESH_SECONDS):
            with contextlib.suppress(NetworkFailure, OSError):
                self.rules.replace(here())

    def close(self):
        if self.closed.is_set():
            return
        self.closed.set()
        for end in self.sockets:
            with contextlib.suppress(OSError):
                end.shutdown(socket.SHUT_RDWR)
            end.close()
        if self.proxy and self.proxy.poll() is None:
            self.proxy.terminate()
            try:
                self.proxy.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proxy.kill()
        shutil.rmtree(self.folder, ignore_errors=True)
