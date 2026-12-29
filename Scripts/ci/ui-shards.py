#!/usr/bin/env python3
import collections
import json
import os
from pathlib import Path
import plistlib
import re
import struct
import subprocess
import sys
import time

VISUAL = 'RedesignUITests/testWorkspaceVisualMatrix'
REDUCED = 'RedesignUITests/testReducedMotionWorkspaceRemainsOperable'
BACKGROUND = 'BackgroundFlowUITests'
SMOKE = [
    'RedesignUITests/testHighContrastKeepsActionsAccessible',
    'MainWindowUITests/testMeetingWaveformExposesSliderAndSupportsKeyboardSeeking',
    'AgentModeUITests',
    'RedesignUITests/testAgentApprovalDescribesEffectAndDenialAndStopReachTheController',
    'RedesignUITests/testActionSearchPreservesSelectionAndCommandClickSelectsSeveral',
    'MainWindowUITests/testMultiMeetingThreadCompletionRequiresConfirmation',
    'MainWindowUITests/testActionThreadSourceCanBeSeparatedAndRestored',
]
SIZES = ['1000x700', '1180x740', '1440x900']
ROUTES = ['today', 'actions', 'meeting', 'transcript', 'review', 'timeline', 'search', 'ask',
          'settings', 'models', 'dictation', 'autocomplete', 'agent']
GROUPS = {
    'runner-1': ['smoke', 'functional-1', 'reduced-motion'],
    'runner-2': ['functional-2', 'background', f'visual-{SIZES[0]}'],
    'runner-3': ['functional-3', f'visual-{SIZES[1]}'],
    'runner-4': ['functional-4', f'visual-{SIZES[2]}'],
}
REDUCED_MOTION_DEFAULTS = [('com.apple.universalaccess', 'reduceMotion'),
                           ('org.localhost.lokalbot.redesign-ci', 'requiresReducedMotion')]


def inventory(root=Path('.')):
    result = []
    for path in sorted((root / 'LokalBotUITests').rglob('*.swift')):
        current = None
        for line in path.read_text().splitlines():
            match = re.match(r'final class (\w+): XCTestCase', line)
            if match:
                current = match[1]
            match = re.match(r'\s+func (test\w+)\(\)', line)
            if match:
                if not current:
                    raise ValueError(f'Unrecognized test class in {path}')
                result.append(current + '/' + match[1])
            elif re.search(r'\bfunc test\w+|@Test\b', line):
                raise ValueError(f'Unrecognized test declaration: {path}: {line}')
    if not result or len(result) != len(set(result)):
        raise ValueError('Empty or duplicate XCTest inventory')
    return sorted(result)


def include_visual(flag=None):
    return os.environ.get('UI_INCLUDE_VISUAL') == 'true' if flag is None else bool(flag)


def plan(include_visual_matrix=None):
    tests = inventory()
    smoke = [test for test in tests if any(test == item or test.startswith(item + '/') for item in SMOKE)]
    if not all(any(test == item or test.startswith(item + '/') for test in smoke) for item in SMOKE):
        raise ValueError('A required smoke selector no longer exists')
    background = [test for test in tests if test.startswith(BACKGROUND + '/')]
    remainder = set(tests) - set(smoke) - set(background) - {REDUCED, VISUAL}
    timings = json.loads(Path('Scripts/ci/ui-durations.json').read_text())
    phases = {'smoke': smoke, 'background': background, 'reduced-motion': [REDUCED]}
    totals = {}
    for members in GROUPS.values():
        shard, = [phase for phase in members if phase.startswith('functional-')]
        totals[shard] = sum(timings.get(test, 30) for phase in members for test in phases.get(phase, []))
        phases[shard] = []
    for test in sorted(remainder, key=lambda test: (-timings.get(test, 30), test)):
        shard = min(totals, key=totals.get)
        phases[shard].append(test)
        totals[shard] += timings.get(test, 30)
    if include_visual(include_visual_matrix):
        phases.update({f'visual-{size}': [VISUAL] for size in SIZES})
    return phases


def timings(logs):
    pattern = re.compile(r"Test Case '-\[LokalBotUITests\.(\w+) (\w+)\]' passed \(([\d.]+) seconds\)")
    seen = collections.defaultdict(list)
    for log in logs:
        for match in pattern.finditer(Path(log).read_text(errors='replace')):
            seen[f'{match[1]}/{match[2]}'].append(float(match[3]))
    tests = [test for phase, members in plan().items() if not phase.startswith('visual-') for test in members]
    known = json.loads(Path('Scripts/ci/ui-durations.json').read_text())
    measured = {test: round(sum(seen[test]) / len(seen[test]), 1) for test in tests if test in seen}
    return {test: measured.get(test, known.get(test)) for test in sorted(tests)
            if test in measured or test in known}


def test_results(node):
    if isinstance(node, dict):
        if node.get('nodeType') == 'Test Case':
            yield node['nodeIdentifier'].removesuffix('()'), node['result']
        for child in node.get('children', node.get('testNodes', [])):
            yield from test_results(child)


def selected_tests(selector):
    selector = selector.removeprefix('LokalBotUITests/')
    selected = [test for test in inventory() if test == selector or test.startswith(selector + '/')]
    if not selected:
        raise ValueError(f'Unknown UI test selector: {selector}')
    return selected


def gate(build, first, matrix, selector='', vm_suite=''):
    if build != 'success' or first != 'success':
        raise ValueError('Build and the critical or focused tests must succeed')
    if vm_suite not in ('', 'skipped'):
        if selector or vm_suite != 'success' or matrix != 'skipped':
            raise ValueError('The full VM suite must succeed with no hosted shards or filter')
        return
    if selector:
        selected_tests(selector)
        if matrix != 'skipped':
            raise ValueError('Focused runs must skip the shard matrix')
    elif matrix != 'success':
        raise ValueError('Every shard must succeed')


def runner_phases(runner, include_visual_matrix=None):
    return [phase for phase in GROUPS[runner] if include_visual(include_visual_matrix) or not phase.startswith('visual-')]


def grouped_phases(include_visual_matrix=None):
    return [phase for runner in GROUPS for phase in runner_phases(runner, include_visual_matrix)]


def reduce_motion(enabled):
    for domain, key in REDUCED_MOTION_DEFAULTS:
        subprocess.run(['defaults', 'write', domain, key, '-bool', 'true' if enabled else 'false'], check=True)


def execute(phase, selected=None):
    if phase == 'all' or phase in GROUPS:
        phases = grouped_phases() if phase == 'all' else runner_phases(phase)
        codes = [execute(member) for member in phases]
        return next((code for code in codes if code), 0)
    if phase == 'visual':
        codes = [execute(f'visual-{size}') for size in SIZES]
        return next((code for code in codes if code), 0)
    if os.environ.get('CI') != 'true':
        raise ValueError('Shard execution is hosted-only')
    runs = {path: path.read_bytes() for path in Path('.build/dd/Build/Products').glob('*.xctestrun')}
    try:
        if phase == 'reduced-motion':
            reduce_motion(True)
        return run_phase(phase, selected)
    finally:
        if phase == 'reduced-motion':
            reduce_motion(False)
        for path, data in runs.items():
            path.write_bytes(data)


def run_phase(phase, selected):
    phases = plan(include_visual_matrix=True if phase.startswith('visual-') else None)
    tests = selected_tests(selected) if phase == 'single' else phases[phase]
    folder = Path('.build/ui-results')
    folder.mkdir(parents=True, exist_ok=True)
    if phase.startswith('visual-') or phase == 'single':
        for run in Path('.build/dd/Build/Products').glob('*.xctestrun'):
            value = plistlib.loads(run.read_bytes())
            for config in value['TestConfigurations']:
                for target in config['TestTargets']:
                    env = target.setdefault('EnvironmentVariables', {})
                    env['LOKALBOT_VISUAL_SIZE'] = phase.removeprefix('visual-') if phase.startswith('visual-') else ''
                    env['LOKALBOT_CAPTURE_MODE'] = os.environ.get('CAPTURE_MODE', 'ready')
                    env['LOKALBOT_VISUAL_EVIDENCE'] = str((folder / 'captures').resolve())
            run.write_bytes(plistlib.dumps(value))
    if phase == 'background':
        for run in Path('.build/dd/Build/Products').glob('*.xctestrun'):
            value = plistlib.loads(run.read_bytes())
            for config in value['TestConfigurations']:
                for target in config['TestTargets']:
                    env = target.setdefault('EnvironmentVariables', {})
                    env['LOKALBOT_TEST_BUN'] = os.environ.get('LOKALBOT_TEST_BUN', '')
                    env['LOKALBOT_STUB_SCRIPT'] = str(Path('LokalBotTests/Fixtures/stub-openai.ts').resolve())
            run.write_bytes(plistlib.dumps(value))
    result_path = folder / f'{phase}.xcresult'
    command = ['bash', 'Scripts/test/ui-tests.sh', '--test-only', '--result', str(result_path)]
    for test in tests:
        command += ['--only', test]
    started = time.monotonic()
    with (folder / f'{phase}.log').open('w') as log:
        process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        for line in process.stdout:
            print(line, end='', flush=True)
            log.write(line)
        code = process.wait()
    report = dict(phase=phase, commit=subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip(),
                  run=os.environ['GITHUB_RUN_ID'], attempt=os.environ['GITHUB_RUN_ATTEMPT'],
                  exit=code, seconds=round(time.monotonic() - started, 2), tests=[])
    if result_path.exists():
        tree = json.loads(subprocess.check_output(['xcrun', 'xcresulttool', 'get', 'test-results', 'tests',
                                                  '--path', str(result_path), '--compact']))
        report['tests'] = list(test_results(tree))
    if code == 0 and (collections.Counter(t for t, status in report['tests']) != collections.Counter(tests)
                      or any(status != 'Passed' for t, status in report['tests'])):
        code = report['exit'] = 1
        print('::error::Selected UI tests were missing, failed or skipped')
    (folder / f'{phase}.json').write_text(json.dumps(report, indent=2))
    if summary := os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(summary, 'a') as stream:
            stream.write(f"| {phase} | {report['seconds']}s | exit {code} |\n")
    return code


def verify(root, phases=None):
    phases = phases or plan()
    commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
    attempt = int(os.environ['GITHUB_RUN_ATTEMPT'])
    for phase, required in phases.items():
        paths = list(root.rglob(f'{phase}.json'))
        if len(paths) != 1:
            raise ValueError(f'Missing or duplicate report: {phase}')
        report = json.loads(paths[0].read_text())
        if ((report['commit'], report['run'], report['exit']) != (commit, os.environ['GITHUB_RUN_ID'], 0)
                or not 1 <= int(report['attempt']) <= attempt):
            raise ValueError(f'Failed or stale shard: {phase}')
        actual = [test for test, status in report['tests']]
        if collections.Counter(actual) != collections.Counter(required):
            raise ValueError(f'Test inventory mismatch: {phase}: expected {required}, got {actual}')
        if any(status != 'Passed' for test, status in report['tests']):
            raise ValueError(f'Failed or skipped required test: {phase}')
    if any(phase.startswith('visual-') for phase in phases):
        expected = {f'{size}-{appearance}-{route}.png' for size in SIZES
                    for appearance in ['light', 'dark'] for route in ROUTES}
        captures = list(root.rglob('captures/*.png'))
        if collections.Counter(p.name for p in captures) != collections.Counter(expected):
            raise ValueError(f'Missing, duplicate or unexpected matrix captures ({len(expected)} required)')
        for path in captures:
            data = path.read_bytes()
            size = tuple(map(int, path.name.split('-')[0].split('x')))
            if data[:8] != b'\x89PNG\r\n\x1a\n' or struct.unpack('>II', data[16:24]) != size:
                raise ValueError(f'Invalid capture dimensions: {path}')
        print(f'Complete UI coverage: {len(inventory())} unique tests and {len(expected)} correctly sized captures.')
    else:
        covered = sum(len(tests) for tests in phases.values())
        print(f'Complete PR UI coverage: {covered} tests verified (visual matrix deferred to scheduled/manual runs).')


if __name__ == '__main__':
    try:
        mode, *args = sys.argv[1:]
        if mode == 'plan':
            print(json.dumps(plan(), indent=2))
        elif mode == 'run':
            sys.exit(execute(*args))
        elif mode == 'gate':
            gate(*args)
        elif mode == 'verify':
            verify(Path(args[0]))
        elif mode == 'timings':
            Path('Scripts/ci/ui-durations.json').write_text(json.dumps(timings(args), indent=2) + '\n')
            durations = json.loads(Path('Scripts/ci/ui-durations.json').read_text())
            phases = plan()
            for runner in GROUPS:
                tests = [test for phase in runner_phases(runner, False) for test in phases[phase]]
                print(f"{runner}: {len(tests)} tests, about {round(sum(durations.get(t, 30) for t in tests))} s")
        else:
            raise ValueError('Expected plan, run, gate, verify or timings')
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
