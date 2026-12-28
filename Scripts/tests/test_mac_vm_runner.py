"""The Mac CI VM: which jobs reach it, what they may keep, and when it stops."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / '.github/workflows'
spec = importlib.util.spec_from_file_location('mac_vm', ROOT / 'Scripts/ci/mac-vm/mac-vm.py')
mac_vm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mac_vm)

HOSTED = '"macos-26"'
OWN = '["self-hosted","lokalbot-mac"]'


def job(workflow, name):
    text = (WORKFLOWS / workflow).read_text()
    return re.split(r'\n  (?=[a-z][\w-]*:\n)', text.split(f'\n  {name}:\n', 1)[1])[0]


def steps(text):
    return re.split(r'\n\s*(?=- (?:name|uses|id): )', text)


class PickerTests(unittest.TestCase):
    def pick(self, runners=None, fails=False, **variables):
        script = (WORKFLOWS / 'pick-mac-runner.yml').read_text().split('        run: |\n', 1)[1]
        script = '\n'.join(line[10:] for line in script.splitlines())
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'runners.json').write_text(json.dumps(dict(runners=runners or [])))
            gh = folder / 'gh'
            gh.write_text('#!/bin/bash\n' + ('echo "HTTP 403" >&2; exit 1\n' if fails else
                                             f'shift 3; exec jq -c "$1" "{folder}/runners.json"\n'))
            gh.chmod(0o755)
            environment = dict(os.environ, PATH=f'{folder}:{os.environ["PATH"]}', GITHUB_REPOSITORY='owner/repository',
                               GITHUB_OUTPUT=str(folder / 'output'), GITHUB_STEP_SUMMARY=str(folder / 'summary'),
                               GH_TOKEN='token', FROM_FORK='false', SWITCH='') | variables
            subprocess.run(['bash', '-e', '-c', script], check=True, capture_output=True, env=environment)
            return (folder / 'output').read_text().strip().removeprefix('runner=')

    def runner(self, status='online', busy=False, label='lokalbot-mac'):
        return dict(status=status, busy=busy, labels=[dict(name='self-hosted'), dict(name=label)])

    def test_an_idle_vm_gets_the_job(self):
        self.assertEqual(self.pick([self.runner()]), OWN)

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
    picked = [('build.yml', 'build'), ('companion-ios.yml', 'ios')]

    def test_only_the_two_jobs_without_secrets_can_reach_the_mac(self):
        users = {path.name for path in WORKFLOWS.glob('*.yml') if 'uses: ./.github/workflows/pick-mac-runner.yml' in path.read_text()}
        self.assertEqual(users, {workflow for workflow, _ in self.picked})
        for path in WORKFLOWS.glob('*.yml'):
            if path.name != 'pick-mac-runner.yml':
                self.assertNotIn('lokalbot-mac', path.read_text(), path.name)
        for workflow, name in self.picked:
            text = job(workflow, name)
            self.assertIn("runs-on: ${{ fromJSON(needs.pick.outputs.runner || '\"macos-26\"') }}", text)
            self.assertNotIn('secrets.', text)
            others = (WORKFLOWS / workflow).read_text().replace(text, '')
            self.assertEqual(others.count('needs.pick.outputs.runner'), 0, workflow)

    def test_a_failed_pick_does_not_skip_a_required_check(self):
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.relevant == 'true' }}", job('build.yml', 'build'))
        self.assertIn('if: ${{ !cancelled() }}', job('companion-ios.yml', 'ios'))

    def test_the_vm_never_writes_a_cache_that_a_release_restores(self):
        texts = [job(*picked) for picked in self.picked]
        texts += [(ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text() for name in ('sync', 'infer')]
        writers = 0
        for text in texts:
            for step in steps(text):
                if 'uses: actions/cache@' in step or 'uses: actions/cache/save@' in step:
                    writers += 1
                    self.assertRegex(step, r"if: .*runner\.environment == 'github-hosted'", step)
        self.assertEqual(writers, 7)

    def test_the_vm_restores_what_github_saved(self):
        def inputs(step):
            return step.split('with:\n', 1)[1].split('\n\n')[0].rstrip()

        texts = [job('build.yml', 'build')]
        texts += [(ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text() for name in ('sync', 'infer')]
        for text in texts:
            hosted = [step for step in steps(text) if 'uses: actions/cache@' in step]
            own = [step for step in steps(text) if 'uses: actions/cache/restore@' in step
                   and "runner.environment == 'self-hosted'" in step]
            self.assertTrue(hosted)
            self.assertEqual([inputs(step) for step in hosted], [inputs(step) for step in own])

    def test_a_cache_hit_counts_the_same_on_both_kinds_of_runner(self):
        for text in (job('build.yml', 'build'), *((ROOT / f'.github/actions/lokalbot-{name}/action.yml').read_text()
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
        self.assertIn(f'xcode-version: "{mac_vm.PINS["XCODE_VERSION"]}"', job('build.yml', 'build'))
        action = (ROOT / '.github/actions/lokalbot-sync/action.yml').read_text()
        self.assertIn(mac_vm.PINS['RUSTUP_SHA256'], action)
        self.assertIn(f'rustup/archive/{mac_vm.PINS["RUSTUP_VERSION"]}/', action)

    def test_the_vm_shares_nothing_with_the_mac(self):
        arguments = mac_vm.run_arguments('job-1')
        self.assertLessEqual({'--no-audio', '--no-clipboard', '--no-usb-accessories'}, set(arguments))
        self.assertFalse([argument for argument in arguments if argument.startswith(('--dir', '--net', '--disk'))])

    def test_private_networks_are_blocked_before_anything_is_allowed_out(self):
        rules = (ROOT / 'Scripts/ci/mac-vm/guest/pf.conf').read_text()
        for network in ('10.0.0.0/8', '100.64.0.0/10', '169.254.0.0/16', '172.16.0.0/12', '192.168.0.0/16', 'fc00::/7', 'fe80::/10'):
            self.assertIn(network, rules)
        self.assertLess(rules.index('to <private4>'), rules.index('pass out quick all'))
        self.assertLess(rules.index('to <private6>'), rules.index('pass out quick all'))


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

    def check(self, command, *arguments):
        self.events.append(command)
        self.kept.add(arguments[1])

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
        github.register = lambda name: self.fail('registered an exposed VM')
        tart = FakeTart()
        with patch.object(mac_vm, 'isolate', side_effect=mac_vm.Failure('a job can reach the router')), \
                patch.object(mac_vm, 'require_space'), self.assertRaises(mac_vm.Failure):
            self.service(github, tart).one_job()
        self.assertEqual(tart.kept, {'lokalbot-ci'})
        self.assertEqual(tart.events[-2:], ['shut down', 'discard'])

    def test_unplugging_the_drive_ends_the_vm_and_the_service(self):
        github = FakeGitHub(busy=1000)
        github.register = lambda name: (7, 'configuration')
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
