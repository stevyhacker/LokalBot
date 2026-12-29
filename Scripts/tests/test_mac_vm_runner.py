"""The Mac CI VM: which jobs reach it, what they may keep, and when it stops."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import socket
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / '.github/workflows'
sys.path.insert(0, str(ROOT / 'Scripts/ci/mac-vm'))
spec = importlib.util.spec_from_file_location('mac_vm', ROOT / 'Scripts/ci/mac-vm/mac-vm.py')
mac_vm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mac_vm)
vm_network = mac_vm.vm_network

HOSTED = '"macos-26"'
OWN = '["self-hosted","lokalbot-mac"]'
UI = '["self-hosted","lokalbot-mac","lokalbot-mac-ui"]'


def job(workflow, name):
    text = (WORKFLOWS / workflow).read_text()
    return re.split(r'\n  (?=[a-z][\w-]*:\n)', text.split(f'\n  {name}:\n', 1)[1])[0]


def steps(text):
    return re.split(r'\n\s*(?=- (?:name|uses|id): )', text)


class PickerTests(unittest.TestCase):
    def pick(self, runners=None, fails=False, replacement=None, waits=0, **variables):
        script = (WORKFLOWS / 'pick-mac-runner.yml').read_text().split('        run: |\n', 1)[1]
        script = '\n'.join(line[10:] for line in script.splitlines())
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'runners.json').write_text(json.dumps(dict(runners=runners or [])))
            gh = folder / 'gh'
            gh.write_text('#!/bin/bash\n' + ('echo "HTTP 403" >&2; exit 1\n' if fails else
                                             f'shift 3; exec jq -c "$1" "{folder}/runners.json"\n'))
            gh.chmod(0o755)
            sleep = folder / 'sleep'
            sleep.write_text('#!/bin/bash\necho "$1" >> waits\ncp replacement.json runners.json\n')
            sleep.chmod(0o755)
            (folder / 'replacement.json').write_text(json.dumps(dict(runners=replacement or [])))
            environment = dict(os.environ, PATH=f'{folder}:{os.environ["PATH"]}', GITHUB_REPOSITORY='owner/repository',
                               GITHUB_OUTPUT=str(folder / 'output'), GITHUB_STEP_SUMMARY=str(folder / 'summary'),
                               GH_TOKEN='token', FROM_FORK='false', SWITCH='', AFTER_VM_BUILD='false', UI='false') | variables
            subprocess.run(['bash', '-e', '-c', script], check=True, capture_output=True, env=environment, cwd=folder, timeout=10)
            delays = (folder / 'waits').read_text().splitlines() if (folder / 'waits').exists() else []
            self.assertEqual(delays, ['15'] * waits)
            return (folder / 'output').read_text().strip().removeprefix('runner=')

    def runner(self, status='online', busy=False, label='lokalbot-mac'):
        return dict(status=status, busy=busy, labels=[dict(name='self-hosted'), dict(name=label)])

    def test_an_idle_vm_gets_the_job(self):
        self.assertEqual(self.pick([self.runner()]), OWN)

    def test_ui_requires_all_labels_on_the_same_idle_vm(self):
        ready = dict(self.runner(), labels=[dict(name=label) for label in mac_vm.runner_request('vm', True)['labels']])
        self.assertEqual(self.pick([ready], UI='true'), UI)
        self.assertEqual(self.pick([ready]), OWN)
        self.assertEqual(self.pick([self.runner()], UI='true', AFTER_VM_BUILD='true', replacement=[ready], waits=1), UI)
        for runners in [[], [self.runner()], [self.runner(), self.runner(label=mac_vm.UI_LABEL)],
                        [self.runner(), dict(ready, busy=True)], [dict(ready, status='offline')]]:
            self.assertEqual(self.pick(runners, UI='true'), HOSTED)
        for env in [dict(FROM_FORK='true'), dict(GH_TOKEN=''), dict(SWITCH='off'), dict(fails=True)]:
            self.assertEqual(self.pick([ready], UI='true', **env), HOSTED)

    def test_only_a_vm_build_gives_the_replacement_time_to_register(self):
        self.assertEqual(self.pick(replacement=[self.runner()]), HOSTED)
        self.assertEqual(self.pick(AFTER_VM_BUILD='true', replacement=[self.runner()], waits=1), OWN)
        self.assertEqual(self.pick([], AFTER_VM_BUILD='true', waits=6), HOSTED)
        self.assertEqual(self.pick([self.runner()], AFTER_VM_BUILD='true'), OWN)
        self.assertEqual(self.pick(fails=True, AFTER_VM_BUILD='true'), HOSTED)
        self.assertEqual(self.pick(AFTER_VM_BUILD='true', FROM_FORK='true'), HOSTED)
        self.assertEqual(self.pick(AFTER_VM_BUILD='true', SWITCH='off'), HOSTED)
        self.assertEqual(self.pick(AFTER_VM_BUILD='true', GH_TOKEN=''), HOSTED)

    def test_everything_else_goes_to_github(self):
        idle = [self.runner()]
        self.assertEqual(self.pick([]), HOSTED)
        self.assertEqual(self.pick([self.runner(busy=True)]), HOSTED)
        self.assertEqual(self.pick([self.runner(status='offline')]), HOSTED)
        self.assertEqual(self.pick([self.runner(label='lokalbot-linux')]), HOSTED)
        self.assertEqual(self.pick(idle, FROM_FORK='true'), HOSTED)
        self.assertEqual(self.pick(idle, SWITCH='off'), HOSTED)
        self.assertEqual(self.pick(idle, GH_TOKEN=''), HOSTED)
        self.assertEqual(self.pick(idle, fails=True), HOSTED)


class WorkflowTests(unittest.TestCase):
    picked = {('build.yml', 'build'): 'pick', ('build.yml', 'tests'): 'pick-tests', ('companion-ios.yml', 'ios'): 'pick',
              ('ui-tests.yml', 'build'): 'pick', ('ui-tests.yml', 'build-smoke'): 'pick-tests'}

    def test_only_the_selected_jobs_without_secrets_can_reach_the_mac(self):
        users = {path.name for path in WORKFLOWS.glob('*.yml') if 'uses: ./.github/workflows/pick-mac-runner.yml' in path.read_text()}
        self.assertEqual(users, {workflow for workflow, _ in self.picked})
        for path in WORKFLOWS.glob('*.yml'):
            if path.name != 'pick-mac-runner.yml':
                self.assertNotIn('lokalbot-mac', path.read_text(), path.name)
        for workflow in users:
            routes = re.findall(r'^    runs-on: .*needs\.([\w-]+)\.outputs\.runner', (WORKFLOWS / workflow).read_text(), re.M)
            self.assertCountEqual(routes, [picker for (path, _), picker in self.picked.items() if path == workflow])
        for (workflow, name), picker in self.picked.items():
            text = job(workflow, name)
            override = ''
            if workflow == 'ui-tests.yml':
                override = 'inputs.build_runner || ' if name == 'build' else 'inputs.runner || '
            self.assertIn("runs-on: ${{ " + override + "fromJSON(needs." + picker + ".outputs.runner || '\"macos-26\"') }}", text)
            self.assertIn("uses: ./.github/workflows/pick-mac-runner.yml", job(workflow, picker))
            self.assertNotIn('secrets.', text)

    def test_unit_tests_recheck_availability_only_after_a_successful_build(self):
        pick = job('build.yml', 'pick-tests')
        self.assertIn('needs: [build, pick]', pick)
        self.assertIn("after_vm_build: ${{ contains(needs.pick.outputs.runner, 'self-hosted') }}", pick)
        self.assertIn('RUNNER_STATUS_TOKEN: ${{ secrets.RUNNER_STATUS_TOKEN }}', pick)
        tests = job('build.yml', 'tests')
        self.assertIn('needs: [build, pick-tests]', tests)
        for gate in (pick, tests):
            self.assertIn("if: ${{ !cancelled() && needs.build.result == 'success' && !inputs.products_only }}", gate)

    def test_a_failed_pick_does_not_skip_a_required_check(self):
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.relevant == 'true' }}", job('build.yml', 'build'))
        self.assertIn('if: ${{ !cancelled() }}', job('companion-ios.yml', 'ios'))

    def test_ui_fallback_after_build_and_hosted_only_runs(self):
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.relevant == 'true' }}", job('ui-tests.yml', 'build'))
        for picker in ('pick', 'pick-tests'):
            text = job('ui-tests.yml', picker)
            self.assertIn("github.event_name == 'pull_request' || inputs.prefer_vm", text)
            self.assertIn("RUNNER_STATUS_TOKEN: ${{ secrets.RUNNER_STATUS_TOKEN }}", text)
        tests = job('ui-tests.yml', 'pick-tests')
        self.assertIn("after_vm_build: ${{ contains(needs.pick.outputs.runner, 'self-hosted') }}", tests)
        self.assertIn("ui: true", tests)
        for name in ('pick-tests', 'build-smoke', 'shards'):
            self.assertIn("!cancelled() && needs.build.result == 'success'", job('ui-tests.yml', name))
        self.assertIn('--raw-field "prefer_vm=true"', (ROOT / 'Scripts/test/ui-tests.sh').read_text())
        self.assertNotIn('prefer_vm=true', (ROOT / 'Scripts/release/prepare-release.sh').read_text())

    def test_the_vm_never_writes_a_cache_that_a_release_restores(self):
        texts = [job(*picked) for picked in self.picked]
        texts += [(ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text() for name in ('sync', 'infer')]
        writers = 0
        for text in texts:
            for step in steps(text):
                if 'uses: actions/cache@' in step or 'uses: actions/cache/save@' in step:
                    writers += 1
                    self.assertRegex(step, r"if: .*runner\.environment == 'github-hosted'", step)
        self.assertEqual(writers, 10)

    def test_the_vm_restores_what_github_saved(self):
        def inputs(step):
            return step.split('with:\n', 1)[1].split('\n\n')[0].rstrip()

        texts = [job('build.yml', 'build'), job('ui-tests.yml', 'build')]
        texts += [(ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text() for name in ('sync', 'infer')]
        for text in texts:
            hosted = [step for step in steps(text) if 'uses: actions/cache@' in step]
            own = [step for step in steps(text) if 'uses: actions/cache/restore@' in step
                   and "runner.environment == 'self-hosted'" in step]
            self.assertTrue(hosted)
            self.assertEqual([inputs(step) for step in hosted], [inputs(step) for step in own])

    def test_a_cache_hit_counts_the_same_on_both_kinds_of_runner(self):
        for text in (job('build.yml', 'build'), job('ui-tests.yml', 'build'), *((ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text()
                                                 for name in ('sync', 'infer'))):
            defined = set(re.findall(r'\bid: ([\w-]+)', text))
            for step in steps(text):
                condition = next(iter(re.findall(r'\n\s+if: (.+)', step)), '')
                used = set(re.findall(r'steps\.([\w-]+)\.outputs\.cache-hit', condition)) - {'compiler-restore'}
                self.assertLessEqual(used, defined)
                if used and "== 'self-hosted'" in condition:
                    self.assertTrue(all(name.endswith('-copy') for name in used), condition)
                elif used and "== 'github-hosted'" in condition:
                    self.assertFalse(any(name.endswith('-copy') for name in used), condition)
                elif used:
                    self.assertEqual({name.removesuffix('-copy') for name in used}, {name for name in used if not name.endswith('-copy')})
                    self.assertEqual(len(used), 2, condition)
            waits = re.findall(r'wait: (.*swift-packages.*)', text)
            self.assertTrue(all('swift-packages-copy' in wait for wait in waits))


class PinTests(unittest.TestCase):
    def test_pins_match_the_workflows(self):
        self.assertRegex(mac_vm.IMAGE, r'@sha256:[0-9a-f]{64}$')
        for workflow, name in WorkflowTests.picked:
            version = mac_vm.PINS['XCODE_VERSION']
            if workflow == 'ui-tests.yml':
                pin = 'build_xcode' if name == 'build' else 'xcode'
                self.assertIn("xcode-version: ${{ inputs." + pin + " || '" + version + "' }}", job(workflow, name))
            else:
                self.assertIn(f'xcode-version: "{version}"', job(workflow, name))
        action = (ROOT / '.github/actions/lokalbot-sync/action.yml').read_text()
        self.assertIn(mac_vm.PINS['RUSTUP_SHA256'], action)
        self.assertIn(f'rustup/archive/{mac_vm.PINS["RUSTUP_VERSION"]}/', action)

    def test_the_vm_shares_nothing_with_the_mac(self):
        arguments = mac_vm.run_arguments('job-1', 7)
        self.assertLessEqual({'--no-audio', '--no-clipboard', '--no-usb-accessories'}, set(arguments))
        self.assertEqual([argument for argument in arguments if argument.startswith(('--dir', '--net', '--disk'))], ['--net-fd=7'])

    def test_private_networks_are_blocked_before_anything_is_allowed_out(self):
        rules = (ROOT / 'Scripts/ci/mac-vm/guest/pf.conf').read_text()
        for network in ('10.0.0.0/8', '100.64.0.0/10', '169.254.0.0/16', '172.16.0.0/12', '192.168.0.0/16', 'fc00::/7', 'fe80::/10'):
            self.assertIn(network, rules)
        self.assertLess(rules.index('to <private4>'), rules.index('pass out quick all'))
        self.assertLess(rules.index('to <private6>'), rules.index('pass out quick all'))


def frame(target, protocol=6, port=443, kind=b'\x08\x00', header=0x45, fragment=0):
    packet = struct.pack('!BBHHHBBH4s4s', header, 0, 40, 1, fragment, 64, protocol, 0,
                         socket.inet_aton('192.168.127.2'), socket.inet_aton(target))
    return bytes(12) + kind + packet + struct.pack('!HH', 40000, port) + bytes(16)


class NetworkFilterTests(unittest.TestCase):
    def setUp(self):
        self.rules = vm_network.Rules([vm_network.ipaddress.ip_network('8.8.4.4/32')])

    def test_public_addresses_are_allowed(self):
        for target in ('1.1.1.1', '140.82.121.4', '8.8.8.8'):
            self.assertTrue(self.rules.allow(frame(target)), target)
            self.assertTrue(self.rules.allow(frame(target, protocol=17, port=53)), target)
        self.assertTrue(self.rules.allow(bytes(12) + b'\x08\x06' + bytes(28)))

    def test_private_networks_the_mac_and_tailscale_are_not(self):
        for target in ('192.168.1.1', '192.168.127.1', '192.168.127.254', '10.0.0.1', '172.16.0.1', '100.100.100.100', '127.0.0.1',
                       '169.254.169.254', '0.0.0.0', '224.0.0.251', '239.255.255.250', '255.255.255.255', '198.18.0.1', '240.0.0.1'):
            for protocol, port in ((6, 443), (17, 53), (17, 68)):
                self.assertFalse(self.rules.allow(frame(target, protocol, port)), target)

    def test_this_networks_own_public_address_is_not_and_changes_with_the_network(self):
        self.assertFalse(self.rules.allow(frame('8.8.4.4')))
        self.rules.replace([vm_network.ipaddress.ip_network('1.1.1.1/32')])
        self.assertTrue(self.rules.allow(frame('8.8.4.4')))
        self.assertFalse(self.rules.allow(frame('1.1.1.1')))

    def test_only_the_first_fragment_of_a_dhcp_request_reaches_the_gateway(self):
        for target in ('255.255.255.255', '192.168.127.1'):
            self.assertTrue(self.rules.allow(frame(target, protocol=17, port=67)))
            self.assertFalse(self.rules.allow(frame(target, protocol=6, port=67)))
            self.assertFalse(self.rules.allow(frame(target, protocol=17, port=67, fragment=1)))
        self.assertFalse(self.rules.allow(frame('192.168.1.1', protocol=17, port=67)))

    def test_anything_the_filter_does_not_read_is_dropped(self):
        for odd in (frame('1.1.1.1', kind=b'\x86\xdd'), frame('1.1.1.1', kind=b'\x81\x00'), frame('1.1.1.1', header=0x46),
                    frame('1.1.1.1', header=0x65), frame('1.1.1.1', protocol=1), frame('1.1.1.1', protocol=4),
                    frame('1.1.1.1', protocol=47), frame('1.1.1.1')[:37], b'', bytes(12)):
            self.assertFalse(self.rules.allow(odd), odd)

    def test_remembered_answers_do_not_grow_without_end(self):
        with patch.object(vm_network, 'REMEMBERED_ADDRESSES', 4):
            for last in range(20):
                self.rules.allow(frame(f'1.1.1.{last}'))
        self.assertLessEqual(len(self.rules.known), 4)

    def test_the_macs_own_networks_are_read_from_its_interfaces(self):
        interfaces = ('en0: flags\n\tinet 203.0.113.9 netmask 0xffffff00 broadcast 203.0.113.255\n'
                      'utun4: flags\n\tinet 100.64.0.9 --> 100.64.0.9 netmask 0xffffffff\n')
        self.assertEqual([str(found) for found in vm_network.own_networks(interfaces)], ['203.0.113.0/24', '100.64.0.9/32'])

    def test_a_vm_does_not_start_without_knowing_the_public_address(self):
        with patch.object(vm_network.subprocess, 'run', return_value=subprocess.CompletedProcess([], 9, '', '')), \
                self.assertRaises(vm_network.NetworkFailure):
            vm_network.public_address()

    def test_a_changed_gvproxy_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder) / 'gvproxy'
            program.write_text('something else')
            with self.assertRaises(vm_network.NetworkFailure):
                vm_network.verify(program)

    def test_gvproxy_offers_the_vm_no_way_back_into_the_mac(self):
        stack = vm_network.CONFIGURATION['stack']
        self.assertEqual(set(stack['nat'].values()), {'192.0.2.1'})
        self.assertFalse({'forwards', 'dns', 'dnsSearchDomains', 'ec2MetadataAccess'} & set(stack))
        self.assertIn('(deny default)', vm_network.SANDBOX)
        self.assertLess(vm_network.SANDBOX.index('(remote ip "*:*")'), vm_network.SANDBOX.index('(deny network-outbound (remote ip "localhost:*"))'))

    def test_frames_pass_the_filter_on_their_way_out_and_all_of_it_ends_together(self):
        class Proxy:
            code = None

            def poll(self):
                return self.code

            def terminate(self):
                self.code = 0

            def wait(self, timeout=None):
                return self.code

        far, near = vm_network.pair()
        self.addCleanup(far.close)

        def connect(network, program, output):
            network.proxy = Proxy()
            network.sockets.append(near)
            return near
        with patch.object(vm_network, 'verify'), patch.object(vm_network.Network, 'connect', connect):
            network = vm_network.Network(Path('gvproxy'), None, self.rules)
        self.addCleanup(network.close)
        vm = network.machine.dup()
        self.addCleanup(vm.close)
        far.settimeout(5)
        vm.settimeout(5)
        allowed, blocked = frame('1.1.1.1'), frame('192.168.1.1')
        vm.send(blocked)
        vm.send(allowed)
        self.assertEqual(far.recv(2048), allowed)
        far.send(blocked)
        self.assertEqual(vm.recv(2048), blocked)
        network.follow(Proxy())
        for _ in range(100):
            if network.closed.is_set() and not network.folder.exists():
                break
            time.sleep(0.05)
        self.assertTrue(network.closed.is_set())
        self.assertFalse(network.folder.exists())
        self.assertEqual(network.proxy.code, 0)


class FakeProcess:
    def __init__(self, lines=(), exits_after=10 ** 6, code=0):
        self.stdout = iter(lines)
        self.left = exits_after
        self.returncode = None
        self.code = code
        self.terminated = False

    def poll(self):
        self.left -= 1
        if self.left < 0 or self.terminated:
            self.returncode = self.code
        return self.returncode

    def terminate(self):
        self.terminated = True

    kill = terminate


class FakeGitHub:
    def __init__(self, busy=0):
        self.busy = busy
        self.removals = 0

    def remove(self, runner):
        self.removals += 1
        self.busy -= 1
        return self.busy < 0


class FakeTart:
    environment = {}

    def __init__(self):
        self.kept = {'lokalbot-ci'}
        self.events = []

    def names(self):
        return set(self.kept)

    def check(self, command, *arguments, **options):
        self.events.append(command)
        if command == 'clone':
            self.kept.add(arguments[1])
        elif command == 'set':
            self.display = arguments
        elif command == 'exec':
            return 'UI ready'

    def boot(self, name, output):
        return FakeProcess()

    def wait_for_guest(self, name, process):
        pass

    def shut_down(self, name, process):
        self.events.append('shut down')

    def discard(self, name):
        self.events.append('discard')
        self.kept.discard(name)


class ServiceTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        (self.home / 'logs').mkdir()
        (self.home / 'lock').touch()
        self.now = 0
        quiet = contextlib.redirect_stdout(io.StringIO())
        quiet.__enter__()
        self.addCleanup(quiet.__exit__, None, None, None)

    def service(self, github, tart=None, mains=True):
        def sleep(seconds):
            self.now += seconds
        service = mac_vm.Service(self.home, tart=tart or FakeTart(), github=github, idle_limit=60,
                                 clock=lambda: self.now, sleep=sleep)
        service.mains = lambda: mains
        return service

    def test_stopping_takes_a_waiting_runner_away_from_github_first(self):
        github = FakeGitHub()
        (self.home / 'stop').touch()
        listener = FakeProcess()
        self.service(github).follow(listener, FakeProcess(), 7)
        self.assertEqual(github.removals, 1)
        self.assertTrue(listener.terminated)

    def test_a_job_that_arrives_while_stopping_still_finishes(self):
        github = FakeGitHub(busy=1000)
        (self.home / 'stop').touch()
        listener = FakeProcess(exits_after=20)
        self.service(github).follow(listener, FakeProcess(), 7)
        self.assertFalse(listener.terminated)

    def test_an_idle_runner_stops_by_itself(self):
        github = FakeGitHub()
        service = self.service(github)
        service.follow(FakeProcess(), FakeProcess(), 7)
        self.assertGreater(self.now, 60)
        self.assertTrue(service.idle)

    def test_battery_power_ends_the_wait_but_not_a_job(self):
        waiting = FakeProcess()
        self.service(FakeGitHub(), mains=False).follow(waiting, FakeProcess(), 7)
        self.assertTrue(waiting.terminated)
        running = FakeProcess(exits_after=20)
        self.service(FakeGitHub(busy=1000), mains=False).follow(running, FakeProcess(), 7)
        self.assertFalse(running.terminated)

    def test_a_vm_that_is_not_isolated_never_registers_and_is_deleted(self):
        github = FakeGitHub()
        github.register = lambda *args: self.fail('registered an exposed VM')
        tart = FakeTart()
        with patch.object(mac_vm, 'isolate', side_effect=mac_vm.Failure('a job can reach the router')), \
                patch.object(mac_vm, 'require_space'), self.assertRaises(mac_vm.Failure):
            self.service(github, tart).one_job()
        self.assertEqual(tart.kept, {'lokalbot-ci'})
        self.assertEqual(tart.events[-2:], ['shut down', 'discard'])

    def test_ui_label_is_optional_and_the_probe_runs_as_the_job_account(self):
        tart = FakeTart()
        for error in (mac_vm.Failure('locked'), subprocess.TimeoutExpired('probe', 15)):
            with patch.object(tart, 'check', side_effect=error) as call:
                self.assertFalse(mac_vm.ui_ready(tart, 'vm'))
                self.assertEqual(call.call_args.args[:4], ('exec', 'vm', mac_vm.GUEST + '/run-as-runner.sh', 'python3'))
                self.assertNotIn(mac_vm.UI_LABEL, mac_vm.runner_request('vm', False)['labels'])
        self.assertTrue(mac_vm.ui_ready(tart, 'vm'))

    def test_unplugging_the_drive_ends_the_vm_and_the_service(self):
        github = FakeGitHub(busy=1000)
        github.register = lambda name, ui: (7, 'configuration')
        tart = FakeTart()
        machine, listener = FakeProcess(), FakeProcess(lines=['Running job: ios'])
        listener.stdin = io.StringIO()
        tart.boot = lambda name, output: machine
        service = self.service(github, tart)
        sleep = service.sleep

        def unplug(seconds):
            (self.home / 'lock').unlink(missing_ok=True)
            sleep(seconds)
        service.sleep = unplug
        with patch.object(mac_vm, 'isolate'), patch.object(mac_vm, 'require_space'), \
                patch.object(mac_vm.subprocess, 'Popen', return_value=listener):
            self.assertEqual(service.serve(), 1)
        self.assertTrue(listener.terminated)
        self.assertTrue(machine.terminated)
        self.assertEqual(tart.display[1:], ('--display', '1920x1080', '--no-display-refit'))
        self.assertNotIn('discard', tart.events)

    def test_repeated_failures_stop_the_service(self):
        service = self.service(FakeGitHub())
        service.idle_limit = 3600
        with patch.object(service, 'one_job', side_effect=mac_vm.Failure('no VM')) as attempts:
            self.assertEqual(service.serve(), 1)
        self.assertEqual(attempts.call_count, mac_vm.MAX_FAILURES)

    def test_only_one_service_holds_the_vm(self):
        with mac_vm.hold(self.home):
            self.assertEqual(mac_vm.holder(self.home), os.getpid())
            with self.assertRaises(mac_vm.Failure), mac_vm.hold(self.home):
                pass
        self.assertIsNone(mac_vm.holder(self.home))


class ReportTests(unittest.TestCase):
    def test_power_source(self):
        self.assertTrue(mac_vm.on_mains("Now drawing from 'AC Power'\n -InternalBattery-0 100%"))
        self.assertFalse(mac_vm.on_mains("Now drawing from 'Battery Power'\n -InternalBattery-0 80%"))

    def test_jobs_left_waiting_for_the_mac_are_reported(self):
        runs = [dict(id=1, html_url='https://example.com/1')]
        jobs = [dict(name='xcodebuild (macOS)', status='queued', labels=['self-hosted', 'lokalbot-mac']),
                dict(name='UI build (macOS)', status='queued', labels=['macos-26']),
                dict(name='done', status='completed', labels=['self-hosted', 'lokalbot-mac'])]
        self.assertEqual(mac_vm.waiting_jobs(runs, lambda run: jobs), [('xcodebuild (macOS)', 'https://example.com/1')])


if __name__ == '__main__':
    unittest.main()
