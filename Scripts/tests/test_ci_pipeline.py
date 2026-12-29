"""Negative controls for artifact reuse, complete coverage, and publication gates."""
import copy
import contextlib
import io
import importlib.util
import json
import os
from pathlib import Path
import struct
import plistlib
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, ROOT / 'Scripts/ci' / file)
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


def run_step(job, name, **variables):
    """Runs the named step's `run: |` script from a job's text as the runner would.

    Returns (exit code, the lines it wrote to GITHUB_OUTPUT, what it printed)."""
    step = job.split(f'      - name: {name}\n', 1)[1]
    body = []
    for line in step.split('        run: |\n', 1)[1].splitlines():
        if line.strip() and not line.startswith(' ' * 10):
            break
        body.append(line[10:])
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder) / 'output'
        output.touch()
        done = subprocess.run(['bash', '-e', '-c', '\n'.join(body)], capture_output=True, text=True,
                              env=dict(os.environ, GITHUB_OUTPUT=str(output), **variables))
        return done.returncode, output.read_text().strip(), done.stdout + done.stderr


release = module('release_candidate', 'release-candidate.py')
shards = module('ui_shards', 'ui-shards.py')
products = module('test_products', 'test-products.py')
compiler = module('compiler_cache', 'compiler-cache.py')
timing = module('ci_timings', 'ci-timings.py')


class PublicationGateTests(unittest.TestCase):
    def setUp(self):
        self.run = dict(id=1, head_sha='candidate', head_branch='master', event='push',
                        status='completed', conclusion='success', run_number=7, run_attempt=1)
        self.jobs = lambda run: [dict(name='Build', conclusion='success')]

    def check(self, runs=None, jobs=None):
        return release.successful_gate(runs or [self.run], jobs or self.jobs, 'candidate', ['Build'])

    def test_success_requires_trusted_exact_commit_and_job(self):
        self.assertEqual(self.check(), 1)
        for change in [dict(head_sha='old'), dict(head_branch='dev'), dict(event='pull_request'),
                       dict(status='in_progress'), dict(conclusion='failure')]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.check([dict(self.run, **change)])
        with self.assertRaises(ValueError):
            self.check(jobs=lambda run: [])
        with self.assertRaises(ValueError):
            self.check(jobs=lambda run: [dict(name='Build', conclusion='skipped')])

    def test_only_ui_and_path_filtered_gates_accept_an_exact_commit_dispatch(self):
        dispatched = dict(self.run, event='workflow_dispatch')
        self.assertEqual(release.successful_gate([dispatched], self.jobs, 'candidate', ['Build'],
                                                 ('push', 'workflow_dispatch')), 1)
        with self.assertRaises(ValueError):
            self.check([dispatched])
        self.assertEqual(release.GATE_EVENTS, {
            'ui-tests.yml': ('push', 'workflow_dispatch'),
            'linux-windows.yml': ('push', 'workflow_dispatch'),
            'companion-ios.yml': ('push', 'workflow_dispatch'),
        })
        for push_only in ['build.yml', 'lint.yml', 'ci-helpers.yml']:
            self.assertEqual(release.GATE_EVENTS.get(push_only, ('push',)), ('push',))
        prepare = (ROOT / 'Scripts/release/prepare-release.sh').read_text()
        self.assertIn('gh workflow run ui-tests.yml --ref master --raw-field "candidate_sha=$sha"', prepare)
        self.assertIn('for workflow in linux-windows.yml companion-ios.yml; do', prepare)
        self.assertIn('python3 Scripts/ci/release-candidate.py gate-covered "$workflow"', prepare)
        self.assertIn('gh workflow run "$workflow" --ref master', prepare)

    def test_linux_windows_and_ios_gates_accept_push_and_workflow_dispatch_and_gate_covered(self):
        all_jobs = [dict(name=name, conclusion='success') for names in release.GATES.values() for name in names]

        for event in ('push', 'workflow_dispatch'):
            with self.subTest(event=event):
                def api(path, event=event):
                    if path == 'git/ref/heads/master':
                        return {'object': {'sha': 'candidate'}}
                    if path.startswith('actions/workflows/'):
                        wf = path.split('/')[2]
                        requested_event = path.split('event=', 1)[1].split('&', 1)[0]
                        expected_event = event if wf in ('linux-windows.yml', 'companion-ios.yml') else 'push'
                        if requested_event != expected_event:
                            return {'workflow_runs': []}
                        return {'workflow_runs': [dict(self.run, id=11, event=expected_event)]}
                    if path.startswith('actions/runs/'):
                        return {'jobs': all_jobs}
                    raise AssertionError(path)

                with patch.object(release, 'command', return_value='candidate'), \
                        patch.object(release, 'api', side_effect=api), \
                        contextlib.redirect_stdout(io.StringIO()):
                    release.gates()

        for push_only in ('build.yml', 'lint.yml', 'ci-helpers.yml'):
            with self.subTest(push_only=push_only):
                def api(path, push_only=push_only):
                    if path == 'git/ref/heads/master':
                        return {'object': {'sha': 'candidate'}}
                    if path.startswith('actions/workflows/'):
                        wf = path.split('/')[2]
                        requested_event = path.split('event=', 1)[1].split('&', 1)[0]
                        if wf == push_only:
                            return {'workflow_runs': [dict(self.run, event='workflow_dispatch')] if requested_event == 'workflow_dispatch' else []}
                        return {'workflow_runs': [dict(self.run, event='push')] if requested_event == 'push' else []}
                    if path.startswith('actions/runs/'):
                        return {'jobs': all_jobs}
                    raise AssertionError(path)

                with patch.object(release, 'command', return_value='candidate'), \
                        patch.object(release, 'api', side_effect=api), \
                        contextlib.redirect_stdout(io.StringIO()):
                    with self.assertRaises(ValueError):
                        release.gates()

        def check_covered(runs, jobs=None):
            def api(path):
                if path.startswith('actions/workflows/linux-windows.yml/runs'):
                    requested_event = path.split('event=', 1)[1].split('&', 1)[0]
                    return {'workflow_runs': [run for run in runs if run['event'] == requested_event]}
                if path.startswith('actions/runs/'):
                    return {'jobs': all_jobs if jobs is None else jobs}
                raise AssertionError(path)

            with patch.object(release, 'api', side_effect=api):
                return release.has_gate_run('linux-windows.yml', 'candidate')

        self.assertFalse(check_covered([]))
        self.assertTrue(check_covered([dict(self.run, event='push', status='in_progress', conclusion=None)]))
        self.assertTrue(check_covered([dict(self.run, event='workflow_dispatch', status='queued', conclusion=None)]))
        self.assertTrue(check_covered([dict(self.run, event='workflow_dispatch')]))
        self.assertFalse(check_covered([dict(self.run, event='workflow_dispatch', conclusion='failure')]))
        self.assertFalse(check_covered([dict(self.run, event='workflow_dispatch')],
                                       jobs=[dict(name='Linux', conclusion='success')]))
        self.assertFalse(check_covered([dict(self.run, event='workflow_dispatch', head_branch='dev')]))

    def test_ui_tests_no_longer_run_on_master_pushes_but_build_still_does(self):
        ui = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        triggers = ui.split('\non:\n', 1)[1].split('\nconcurrency:', 1)[0]
        self.assertNotIn('\n  push:', triggers)
        build = (ROOT / '.github/workflows/build.yml').read_text()
        self.assertIn('\n  push:\n    branches: [master, dev]', build)
        job = build.split('\n  build:\n', 1)[1].split('    steps:', 1)[0]
        self.assertIn('needs: [changes, pick]', job)
        self.assertIn("if: ${{ !cancelled() && needs.changes.outputs.relevant == 'true' }}", job)

    def test_new_failed_run_or_attempt_overrides_old_success(self):
        for newer in [dict(self.run, id=2, run_number=8, conclusion='failure'),
                      dict(self.run, run_attempt=2, conclusion='failure')]:
            with self.assertRaises(ValueError):
                self.check([self.run, newer])

    def test_superseded_candidate_fails_before_gates(self):
        with patch.object(release, 'command', return_value='old'), patch.object(
                release, 'api', return_value={'object': {'sha': 'new'}}):
            with self.assertRaises(ValueError):
                release.gates()

    def test_prepared_artifact_rejects_metadata_run_and_byte_changes(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / 'app.zip'
            archive.write_bytes(b'candidate')
            identity = dict(commit='exact', tree='source', version='0.8.1', build='31', xcode='26.3')
            saved = dict(identity=identity, run='12', attempt='1', sha256=release.digest(archive))
            release.validate_prepared(saved, identity, 12, archive, 1)
            for key in identity:
                changed = dict(identity, **{key: 'different'})
                with self.assertRaises(ValueError):
                    release.validate_prepared(saved, changed, 12, archive, 1)
            with self.assertRaises(ValueError):
                release.validate_prepared(saved, identity, 13, archive, 1)
            archive.write_bytes(b'tampered')
            with self.assertRaises(ValueError):
                release.validate_prepared(saved, identity, 12, archive, 1)

    def test_no_prepare_artifact_uses_explicit_cold_fallback(self):
        with patch.object(release, 'checkout_identity', return_value={'commit': 'sha'}), patch.object(
                release, 'api', return_value={'workflow_runs': []}), patch.object(release.subprocess, 'run') as run:
            release.restore()
            run.assert_not_called()

    def test_gates_include_linux_windows_and_ios_and_match_workflow_job_names(self):
        self.assertEqual(release.GATES['linux-windows.yml'], ['Linux', 'Windows'])
        self.assertEqual(release.GATES['companion-ios.yml'], ['Kit tests, app build and end-to-end test'])
        for workflow, required in release.GATES.items():
            text = (ROOT / '.github/workflows' / workflow).read_text()
            for name in required:
                with self.subTest(workflow=workflow, job=name):
                    if workflow == 'ui-tests.yml' and name == 'XCUITest (macOS)':
                        self.assertRegex(text, re.compile(r"^    name: .*\|\| 'XCUITest \(macOS\)'", re.M))
                    else:
                        self.assertIn(f'    name: {name}\n', text)

    def test_missing_or_failed_linux_windows_or_ios_gate_blocks_release(self):
        base_run = dict(id=1, head_sha='candidate', head_branch='master', event='push',
                        status='completed', conclusion='success', run_number=3, run_attempt=1)
        all_jobs = [dict(name=name, conclusion='success') for names in release.GATES.values() for name in names]

        for failing_workflow, mode in [
            ('linux-windows.yml', 'missing_run'),
            ('linux-windows.yml', 'failed_run'),
            ('linux-windows.yml', 'missing_windows'),
            ('companion-ios.yml', 'missing_run'),
            ('companion-ios.yml', 'failed_run'),
            ('companion-ios.yml', 'skipped_job'),
        ]:
            with self.subTest(workflow=failing_workflow, mode=mode):
                def api(path, failing_workflow=failing_workflow, mode=mode):
                    if path == 'git/ref/heads/master':
                        return {'object': {'sha': 'candidate'}}
                    if path.startswith('actions/workflows/'):
                        wf = path.split('/')[2]
                        if wf == failing_workflow and mode == 'missing_run':
                            return {'workflow_runs': []}
                        conclusion = 'failure' if wf == failing_workflow and mode == 'failed_run' else 'success'
                        run_id = 99 if wf == failing_workflow else 1
                        return {'workflow_runs': [dict(base_run, id=run_id, conclusion=conclusion)]}
                    if path.startswith('actions/runs/99/jobs'):
                        if mode == 'missing_windows':
                            return {'jobs': [dict(name='Linux', conclusion='success')]}
                        if mode == 'skipped_job':
                            return {'jobs': [dict(name='Kit tests, app build and end-to-end test', conclusion='skipped')]}
                        return {'jobs': all_jobs}
                    if path.startswith('actions/runs/'):
                        return {'jobs': all_jobs}
                    raise AssertionError(path)

                with patch.object(release, 'command', return_value='candidate'), \
                        patch.object(release, 'api', side_effect=api), \
                        contextlib.redirect_stdout(io.StringIO()):
                    with self.assertRaises(ValueError):
                        release.gates()


class MergedPullRequestUITests(unittest.TestCase):
    """The release accepts the merged pull request's UI run only when that run
    was a full one and tested the candidate's exact tree."""

    def setUp(self):
        self.env = patch.dict(os.environ, GITHUB_REPOSITORY='owner/Repo')
        self.env.start()
        self.addCleanup(self.env.stop)
        self.parents = 'merge base head'
        self.trees = {'merge^{tree}': 'tree', 'head^{tree}': 'tree'}
        self.pull = dict(merge_commit_sha='merge', merged_at='2026-10-21T17:57:04Z', base=dict(ref='master'),
                         head=dict(sha='head', ref='feature', repo=dict(full_name='owner/repo')))
        self.run = dict(id=5, head_sha='head', head_branch='feature', event='pull_request', status='completed',
                        conclusion='success', run_number=9, run_attempt=1, head_repository=dict(full_name='owner/repo'))
        self.jobs = [dict(name='XCUITest (macOS)', conclusion='success'), dict(name='UI build (macOS)', conclusion='success')]
        self.ancestor = True

    def command(self, *args):
        if args[:2] == ('git', 'rev-list'):
            return self.parents
        if args[:2] == ('git', 'rev-parse'):
            return self.trees[args[2]]
        raise AssertionError(args)

    def api(self, path):
        if path.startswith('commits/'):
            return [self.pull]
        if path.startswith('actions/workflows/ui-tests.yml/runs'):
            return {'workflow_runs': [self.run]}
        if path.startswith('actions/runs/'):
            return {'jobs': self.jobs}
        raise AssertionError(path)

    def check(self):
        with patch.object(release, 'command', side_effect=self.command), \
                patch.object(release, 'api', side_effect=self.api), \
                patch.object(release, 'is_ancestor', side_effect=lambda older, newer: self.ancestor):
            return release.merged_pull_request_ui('merge')

    def refused(self):
        with self.assertRaises(ValueError):
            self.check()

    def test_full_run_on_the_identical_tree_counts(self):
        self.assertEqual(self.check(), 5)

    def test_candidate_must_merge_a_pull_request_from_this_repository_into_master(self):
        for change in ['single parent', 'fork', 'other base', 'other head', 'unmerged']:
            with self.subTest(change=change):
                self.setUp()
                if change == 'single parent':
                    self.parents = 'merge base'
                elif change == 'fork':
                    self.pull['head']['repo'] = dict(full_name='someone/repo')
                elif change == 'other base':
                    self.pull['base']['ref'] = 'dev'
                elif change == 'other head':
                    self.pull['head']['sha'] = 'elsewhere'
                else:
                    self.pull['merged_at'] = None
                self.refused()

    def test_tree_must_match_and_the_head_must_contain_master(self):
        self.trees['head^{tree}'] = 'other'
        self.refused()
        self.setUp()
        self.ancestor = False
        self.refused()

    def test_the_suite_must_have_run_and_passed_in_the_newest_run(self):
        self.jobs = [dict(name='XCUITest (macOS)', conclusion='success'), dict(name='UI build (macOS)', conclusion='skipped')]
        self.refused()
        self.setUp()
        self.run = dict(self.run, conclusion='failure')
        self.refused()
        self.setUp()
        self.run = dict(self.run, head_repository=dict(full_name='someone/repo'))
        self.refused()

    def test_an_exact_commit_ui_run_decides_on_its_own(self):
        exact = dict(id=1, head_sha='merge', head_branch='master', event='workflow_dispatch', status='completed',
                     conclusion='failure', run_number=3, run_attempt=1)

        def api(path):
            if path == 'git/ref/heads/master':
                return {'object': {'sha': 'merge'}}
            if path.startswith('actions/workflows/ui-tests.yml/runs?head_sha=merge'):
                return {'workflow_runs': [exact] if 'workflow_dispatch' in path else []}
            if path.startswith('actions/workflows/'):
                return {'workflow_runs': [dict(exact, id=2, event='push', conclusion='success')]}
            if path.startswith('actions/runs/'):
                return {'jobs': [dict(name=name, conclusion='success') for names in release.GATES.values() for name in names]}
            raise AssertionError(path)

        with patch.object(release, 'command', return_value='merge'), patch.object(release, 'api', side_effect=api), \
                patch.object(release, 'merged_pull_request_ui') as fallback, contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaises(ValueError):
                release.gates()
            fallback.assert_not_called()

    def test_prepare_release_skips_the_dispatch_only_when_covered(self):
        prepare = (ROOT / 'Scripts/release/prepare-release.sh').read_text()
        self.assertIn('if python3 Scripts/ci/release-candidate.py ui-covered; then', prepare)
        release_workflow = (ROOT / '.github/workflows/release.yml').read_text()
        self.assertIn('pull-requests: read', release_workflow)


class LaterWebsiteCommitsTests(unittest.TestCase):
    """A candidate may sit behind master only by commits that can't reach a release."""

    def setUp(self):
        self.comparison = None

    def api(self, path):
        if path == 'git/ref/heads/master':
            return {'object': {'sha': 'tip'}}
        self.assertEqual(path, 'compare/candidate...tip')
        return self.comparison

    def ahead(self, *paths):
        return dict(status='ahead', ahead_by=2, behind_by=0, files=[dict(filename=path) for path in paths])

    def check(self):
        with patch.object(release, 'command', return_value='candidate'), patch.object(release, 'api', side_effect=self.api), \
                contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(release.trusted_candidate(), 'candidate')
        return output.getvalue()

    def refused(self):
        with self.assertRaises(ValueError):
            self.check()

    def test_the_tip_itself_needs_no_comparison(self):
        with patch.object(release, 'command', return_value='tip'), patch.object(release, 'api', side_effect=self.api):
            self.assertEqual(release.trusted_candidate(), 'tip')

    def test_later_website_and_docs_files_keep_the_candidate(self):
        self.comparison = self.ahead('Website/public/index.html', 'Docs/plan.md', 'Video/demo.mp4', 'README.md',
                                     'Website/generator/render_web.py')
        self.assertIn('past this candidate by 5 website or docs files', self.check())

    def test_anything_a_release_could_ship_refuses(self):
        for path in ['LokalBot/AppState.swift', 'LokalBot/Info.plist', 'project.yml', 'PRIVACY.md',
                     'LinuxWindows/Cargo.toml', 'Companion/android/app/build.gradle.kts',
                     'LokalBot.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved',
                     'Scripts/release/release-notes/v9.9.9.md', 'Scripts/release/build-mcpb.sh', 'Scripts/ci/release-candidate.py',
                     '.github/workflows/release.yml', 'webhooks/index.html']:
            with self.subTest(path=path):
                self.comparison = self.ahead(path)
                self.refused()
                self.comparison = self.ahead('Website/public/index.html', path)
                self.refused()

    def test_a_rename_out_of_the_app_refuses(self):
        self.comparison = self.ahead('Website/public/AppState.swift')
        self.comparison['files'][0].update(status='renamed', previous_filename='LokalBot/AppState.swift')
        self.refused()
        self.comparison['files'][0]['previous_filename'] = 'Website/public/old.html'
        self.check()

    def test_a_candidate_off_master_refuses(self):
        for change in [dict(status='behind'), dict(status='diverged', behind_by=1), dict(status='identical'),
                       dict(behind_by=1), dict(status=None)]:
            with self.subTest(change=change):
                self.comparison = dict(self.ahead('Website/public/index.html'), **change)
                self.refused()

    def test_an_empty_or_possibly_cut_short_file_list_refuses(self):
        self.comparison = self.ahead()
        self.refused()
        self.comparison = dict(status='ahead', behind_by=0)
        self.refused()
        self.comparison = self.ahead(*[f'Website/public/{index}.html' for index in range(release.COMPARE_FILE_LIMIT)])
        self.refused()
        self.comparison = self.ahead(*[f'Website/public/{index}.html' for index in range(release.COMPARE_FILE_LIMIT - 1)])
        self.check()

    def gates_with(self, head_sha):
        run = dict(id=1, head_sha=head_sha, head_branch='master', event='push', status='completed',
                   conclusion='success', run_number=3, run_attempt=1)
        self.comparison = self.ahead('Website/public/index.html')

        def api(path):
            if path.startswith('actions/workflows/'):
                return {'workflow_runs': [run] if f'head_sha={head_sha}' in path else []}
            if path.startswith('actions/runs/'):
                return {'jobs': [dict(name=name, conclusion='success') for names in release.GATES.values() for name in names]}
            return self.api(path)

        with patch.object(release, 'command', return_value='candidate'), patch.object(release, 'api', side_effect=api), \
                patch.object(release, 'merged_pull_request_ui', side_effect=ValueError('no UI run')), \
                contextlib.redirect_stdout(io.StringIO()):
            release.gates()

    def test_gates_stay_bound_to_the_candidates_own_runs(self):
        self.gates_with('candidate')
        with self.assertRaises(ValueError):
            self.gates_with('tip')

    def test_preparing_refuses_a_commit_that_gets_no_build(self):
        def command(*args):
            if args[:2] == ('git', 'rev-parse'):
                return 'candidate'
            self.assertEqual(args, ('git', 'diff', '--name-only', 'candidate^', 'candidate'))
            return self.changed

        def api(path):
            return {'object': {'sha': 'candidate'}}

        with patch.object(release, 'command', side_effect=command), patch.object(release, 'api', side_effect=api):
            self.changed = 'LokalBot/Info.plist\nWebsite/public/index.html'
            release.check_candidate()
            self.changed = 'Website/public/index.html\nDocs/plan.md'
            with self.assertRaises(ValueError):
                release.check_candidate()

    def test_prepare_release_dispatches_only_on_the_tip(self):
        prepare = (ROOT / 'Scripts/release/prepare-release.sh').read_text()
        self.assertLess(prepare.index('release-candidate.py candidate'), prepare.index('gh workflow run'))
        moved = prepare.index('if [ "$sha" != "$remote_sha" ]; then')
        self.assertLess(moved, prepare.index('gh workflow run release.yml'))
        self.assertIn('exit 0', prepare[moved:prepare.index('gh workflow run release.yml')])

    def test_a_website_push_starts_nothing_that_cancels_a_candidates_gates(self):
        for workflow in ['build.yml', 'ci-helpers.yml']:
            with self.subTest(workflow=workflow):
                text = (ROOT / '.github/workflows' / workflow).read_text()
                push = text.split('\n  push:\n', 1)[1].split('\nconcurrency:', 1)[0]
                listed = [line.strip()[2:].strip('"') for line in push.splitlines() if line.strip().startswith('- ')]
                self.assertEqual(sorted(listed), sorted(release.relevance.DOCS_ONLY))
                self.assertNotIn('paths-ignore', text.split('\n  push:\n', 1)[0])
        docs_samples = ['Website/public/index.html', 'Docs/plan.md', 'README.md',
                        'Video/demo.mp4', 'Assets/icon.png', 'Distribution/npm/package.json', 'wrangler.jsonc']
        for workflow, bump_paths in [
            ('linux-windows.yml', ['LinuxWindows/Cargo.toml', 'LinuxWindows/Cargo.lock']),
            ('companion-ios.yml', ['Companion/ios/project.yml', 'LinuxWindows/Cargo.lock']),
        ]:
            with self.subTest(workflow=workflow):
                text = (ROOT / '.github/workflows' / workflow).read_text()
                push = text.split('\n  push:\n', 1)[1].split('\n  pull_request:\n', 1)[0]
                self.assertIn('\n    paths:\n', push)
                self.assertNotIn('paths-ignore', push)
                patterns = [line.strip()[2:].strip('"') for line in push.splitlines() if line.strip().startswith('- ')]
                positive = [pattern for pattern in patterns if not pattern.startswith('!')]
                for sample in docs_samples:
                    self.assertFalse(any(release.relevance.ui.matches(sample, pattern) for pattern in positive), sample)
                for path in bump_paths:
                    self.assertTrue(any(release.relevance.ui.matches(path, pattern) for pattern in positive), path)
        lint = (ROOT / '.github/workflows/lint.yml').read_text()
        self.assertIn("group: lint-${{ github.ref == 'refs/heads/master' && github.sha || github.ref }}", lint)
        ui = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        self.assertNotIn('\n  push:', ui.split('\non:\n', 1)[1].split('\nconcurrency:', 1)[0])
        self.assertEqual(
            set(release.GATES),
            {'build.yml', 'ci-helpers.yml', 'companion-ios.yml', 'lint.yml', 'linux-windows.yml', 'ui-tests.yml'},
        )


class CompleteCoverageTests(unittest.TestCase):
    def setUp(self):
        self.original = Path.cwd()
        os.chdir(ROOT)
        self.addCleanup(os.chdir, self.original)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.plan = shards.plan(include_visual_matrix=True)
        self.env = patch.dict(os.environ, GITHUB_RUN_ID='42', GITHUB_RUN_ATTEMPT='1', UI_INCLUDE_VISUAL='true')
        self.env.start()
        self.addCleanup(self.env.stop)
        self.sha = patch.object(shards.subprocess, 'check_output', return_value='candidate')
        self.sha.start()
        self.addCleanup(self.sha.stop)
        for phase, tests in self.plan.items():
            (self.root / f'{phase}.json').write_text(json.dumps(dict(
                commit='candidate', run='42', attempt='1', exit=0, tests=[[t, 'Passed'] for t in tests])))
        captures = self.root / 'captures'
        captures.mkdir()
        for size in shards.SIZES:
            for appearance in ['light', 'dark']:
                for route in shards.ROUTES:
                    header = b'\x89PNG\r\n\x1a\n' + b'\0' * 8 + struct.pack('>II', *map(int, size.split('x')))
                    (captures / f'{size}-{appearance}-{route}.png').write_bytes(header)

    def verify(self):
        shards.verify(self.root, self.plan)

    def test_partition_is_complete_without_duplicate_functional_tests(self):
        tests = [test for phase, selected in self.plan.items() if not phase.startswith('visual-') for test in selected]
        self.assertEqual(len(tests), len(set(tests)))
        self.assertEqual(set(tests) | {shards.VISUAL}, set(shards.inventory()))
        self.verify()

    def test_pr_mode_skips_visual_matrix_and_verifies_without_captures(self):
        pr_plan = shards.plan(include_visual_matrix=False)
        self.assertFalse(any(phase.startswith('visual-') for phase in pr_plan))
        self.assertNotIn(shards.VISUAL, [t for tests in pr_plan.values() for t in tests])
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for phase, tests in pr_plan.items():
                (root / f'{phase}.json').write_text(json.dumps(dict(
                    commit='candidate', run='42', attempt='1', exit=0, tests=[[t, 'Passed'] for t in tests])))
            shards.verify(root, pr_plan)

    def test_explicit_visual_phase_enables_visual_plan_without_env(self):
        seen = []
        with patch.dict(os.environ, {'CI': 'true', 'UI_INCLUDE_VISUAL': ''}), \
                patch.object(shards, 'run_phase', side_effect=lambda phase, selected: (seen.append(phase), 0)[1]):
            self.assertEqual(shards.execute('visual'), 0)
        self.assertEqual(seen, [f'visual-{size}' for size in shards.SIZES])
        with tempfile.TemporaryDirectory() as folder:
            previous = os.getcwd()
            os.chdir(folder)
            try:
                with patch.dict(os.environ, {'UI_INCLUDE_VISUAL': ''}), \
                        patch.object(shards, 'plan', return_value=self.plan) as mocked, \
                        patch.object(shards.subprocess, 'Popen', side_effect=RuntimeError('stop-after-plan')):
                    with self.assertRaisesRegex(RuntimeError, 'stop-after-plan'):
                        shards.run_phase('visual-1000x700', None)
            finally:
                os.chdir(previous)
        mocked.assert_called_once_with(include_visual_matrix=True)

    def test_missing_failed_skipped_stale_or_duplicate_test_rejected(self):
        path = self.root / 'smoke.json'
        original = json.loads(path.read_text())
        variants = [dict(original, commit='old'), dict(original, attempt='2'), dict(original, exit=65),
                    dict(original, tests=original['tests'][1:]),
                    dict(original, tests=original['tests'] + [original['tests'][0]])]
        for status in ['Failed', 'Skipped']:
            changed = copy.deepcopy(original)
            changed['tests'][0][1] = status
            variants.append(changed)
        for variant in variants:
            path.write_text(json.dumps(variant))
            with self.assertRaises(ValueError):
                self.verify()
        path.unlink()
        with self.assertRaises(ValueError):
            self.verify()

    def test_reports_from_an_earlier_attempt_of_the_same_run_pass(self):
        with patch.dict(os.environ, GITHUB_RUN_ATTEMPT='3'):
            self.verify()
            path = self.root / 'smoke.json'
            original = json.loads(path.read_text())
            for variant in [dict(original, attempt='4'), dict(original, attempt='0'), dict(original, run='41')]:
                path.write_text(json.dumps(variant))
                with self.subTest(variant=variant), self.assertRaises(ValueError):
                    self.verify()

    def test_missing_or_wrong_sized_capture_fails(self):
        path = next((self.root / 'captures').glob('*.png'))
        original = path.read_bytes()
        path.write_bytes(original[:16] + struct.pack('>II', 20, 30))
        with self.assertRaises(ValueError):
            self.verify()
        path.unlink()
        with self.assertRaises(ValueError):
            self.verify()

    def test_nested_test_sources_are_included(self):
        nested = self.root / 'LokalBotUITests/Navigation/NestedTests.swift'
        nested.parent.mkdir(parents=True)
        nested.write_text('final class NestedTests: XCTestCase {\n    func testNewRoute() {}\n}\n')
        self.assertEqual(shards.inventory(self.root), ['NestedTests/testNewRoute'])

    def test_test_result_parser_reads_leaf_statuses(self):
        tree = {'testNodes': [{'children': [{'nodeType': 'Test Case', 'nodeIdentifier': 'Suite/testOne()',
                                          'result': 'Passed'}]}]}
        self.assertEqual(list(shards.test_results(tree)), [('Suite/testOne', 'Passed')])


class ParallelGateTests(unittest.TestCase):
    def test_critical_job_and_matrix_depend_only_on_build(self):
        workflow = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        for job in ['build-smoke', 'shards']:
            block = workflow.split(f'  {job}:\n', 1)[1].split('    steps:', 1)[0]
            self.assertIn('    needs: build\n', block)
        self.assertIn('needs: [changes, build, build-smoke, shards]', workflow)
        self.assertNotIn('  reduced-motion:\n', workflow)
        build_block = workflow.split('  build:\n', 1)[1].split('    steps:', 1)[0]
        self.assertIn("    needs: changes\n", build_block)
        self.assertIn("if: needs.changes.outputs.relevant == 'true'", build_block)
        self.assertIn('cancel-in-progress: true', workflow)
        self.assertIn('name: UI build and critical tests', workflow)
        self.assertIn('XCUITest (macOS)', workflow)

    def test_missing_failed_skipped_or_cancelled_jobs_block_full_gate(self):
        shards.gate('success', 'success', 'success')
        for index in range(3):
            for bad in ['', 'failure', 'skipped', 'cancelled']:
                values = ['success'] * 3
                values[index] = bad
                with self.subTest(index=index, bad=bad), self.assertRaises(ValueError):
                    shards.gate(*values)

    def test_filtered_run_requires_selected_job_and_skips_matrix(self):
        with patch.object(shards, 'inventory', return_value=['Suite/testOne', 'Suite/testTwo']):
            shards.gate('success', 'success', 'skipped', 'Suite/testOne')
            self.assertEqual(shards.selected_tests('Suite'), ['Suite/testOne', 'Suite/testTwo'])
            self.assertEqual(shards.selected_tests('LokalBotUITests/Suite/testOne'), ['Suite/testOne'])
            shards.gate('success', 'success', 'skipped', 'LokalBotUITests/Suite/testOne')
            for values in [('success', 'failure', 'skipped', 'Suite/testOne'),
                           ('success', 'success', 'skipped', 'Suite/typo'),
                           ('success', 'success', 'success', 'Suite/testOne')]:
                with self.assertRaises(ValueError):
                    shards.gate(*values)


    def test_background_flows_run_only_in_their_own_shard(self):
        with patch.object(shards, 'inventory', return_value=[
                'BackgroundFlowUITests/testA', 'MainWindowUITests/testB', *shards.SMOKE,
                shards.REDUCED, shards.VISUAL]):
            with patch.object(shards, 'SMOKE', []):
                plan = shards.plan()
        self.assertEqual(plan['background'], ['BackgroundFlowUITests/testA'])
        for phase, tests in plan.items():
            if phase != 'background':
                self.assertNotIn('BackgroundFlowUITests/testA', tests)
        workflow = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        self.assertIn('background', shards.GROUPS['runner-2'])
        self.assertIn('fetch-bun.sh', workflow.split('\n  shards:\n', 1)[1].split('\n  complete:\n', 1)[0])

    def test_four_runners_run_every_planned_phase_once(self):
        for visual in (False, True):
            self.assertCountEqual(shards.grouped_phases(visual), shards.plan(visual).keys())
        workflow = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        first = workflow.split('\n  build-smoke:\n', 1)[1].split('\n  shards:\n', 1)[0]
        matrix = workflow.split('\n  shards:\n', 1)[1].split('\n  complete:\n', 1)[0]
        self.assertIn('python3 Scripts/ci/ui-shards.py run runner-1\n', first)
        self.assertIn('fail-fast: false', matrix)
        self.assertIn("if: github.event_name != 'workflow_dispatch' || inputs.filter == ''", matrix)
        groups = re.search(r'group: \[([^]]+)\]', matrix).group(1).split(', ')
        self.assertEqual(len(groups), 3)
        self.assertCountEqual(['runner-1', *groups], shards.GROUPS.keys())
        self.assertIn('python3 Scripts/ci/ui-shards.py run "${{ matrix.group }}"', matrix)
        self.assertIn('name: ui-results-${{ matrix.group }}', matrix)
        self.assertIn("if: matrix.group == 'runner-2'", matrix)
        for group in groups:
            self.assertEqual(sum(p.startswith('visual-') for p in shards.runner_phases(group, True)), 1)

    def test_a_group_runs_every_phase_after_a_failure_and_restores_each_phase(self):
        with tempfile.TemporaryDirectory() as temp:
            original = Path.cwd()
            os.chdir(temp)
            try:
                run = Path('.build/dd/Build/Products/Fixture.xctestrun')
                run.parent.mkdir(parents=True)
                run.write_bytes(b'original')
                calls, motion = [], []
                def phase(name, selected):
                    calls.append((name, run.read_bytes()))
                    run.write_bytes(b'changed by ' + name.encode())
                    return 1 if name == 'smoke' else 0
                with patch.dict(os.environ, CI='true'), \
                        patch.object(shards, 'run_phase', side_effect=phase), \
                        patch.object(shards, 'reduce_motion', side_effect=motion.append):
                    self.assertEqual(shards.execute('runner-1'), 1)
            finally:
                os.chdir(original)
        self.assertEqual([name for name, _ in calls], shards.GROUPS['runner-1'])
        self.assertTrue(all(data == b'original' for _, data in calls))
        self.assertEqual(motion, [True, False])

    def test_visual_runs_every_size_and_reports_the_first_failure(self):
        calls = []
        real = shards.execute
        def fake(phase, selected=None):
            if phase == 'visual':
                return real(phase, selected)
            calls.append(phase)
            return 1 if phase == 'visual-1180x740' else 0
        with patch.object(shards, 'execute', side_effect=fake):
            self.assertEqual(shards.execute('visual'), 1)
        self.assertEqual(calls, [f'visual-{size}' for size in shards.SIZES])


class MacOnlyHelperTestsTests(unittest.TestCase):
    def test_every_macos_only_helper_test_runs_in_build(self):
        build = (ROOT / '.github/workflows/build.yml').read_text()
        step = build.split('id: macos-helpers\n', 1)[1].split('      - name:', 1)[0]
        selected = set(re.findall(r'-k (\w+)', step))
        skipped = set()
        for path in (ROOT / 'Scripts/tests').glob('test_*.py'):
            skipped |= set(re.findall(r'@unittest\.skipUnless\(sys\.platform == "darwin"[^\n]*\)\nclass (\w+)',
                                      path.read_text()))
        self.assertTrue(skipped)
        self.assertEqual(skipped, selected)


class NightlyTests(unittest.TestCase):
    def test_nightly_build_only_compiles_and_a_failed_build_opens_an_issue(self):
        build = (ROOT / '.github/workflows/build.yml').read_text()
        nightly = (ROOT / '.github/workflows/nightly.yml').read_text()
        self.assertIn('products_only:', build.split('workflow_call:', 1)[1].split('pull_request:', 1)[0])
        tests = build.split('\n  tests:\n', 1)[1].split('    steps:', 1)[0]
        self.assertIn("if: ${{ !cancelled() && needs.build.result == 'success' && !inputs.products_only }}", tests)
        report = build.split('\n  day-in-the-life:\n', 1)[1].split('    steps:', 1)[0]
        self.assertIn('needs: tests', report)
        self.assertIn("needs.tests.result != 'skipped'", report)
        call = nightly.split('\n  build:\n', 1)[1].split('\n  model-drift:', 1)[0]
        self.assertIn('products_only: true', call)
        failed = nightly.split('\n  build-failed:\n', 1)[1]
        self.assertIn('needs: build', failed)
        self.assertIn("if: failure() && github.event_name == 'schedule' && github.repository == 'stevyhacker/LokalBot'", failed)
        self.assertIn('gh issue create', failed)

    def test_a_drift_run_that_could_not_record_opens_an_issue(self):
        nightly = (ROOT / '.github/workflows/nightly.yml').read_text()
        job = nightly.split('\n  model-drift:\n', 1)[1].split('\n  model-drift-report:\n', 1)[0]
        report = nightly.split('\n  model-drift-report:\n', 1)[1].split('\n  day-in-the-life-real:\n', 1)[0]
        compare = job.split('      - name: Compare with committed recordings\n', 1)[1].split('      - ', 1)[0]
        self.assertNotIn('continue-on-error', job)
        self.assertNotIn('|| true', compare)
        self.assertNotIn('issues: write', job)
        self.assertIn('needs: model-drift', report)
        self.assertIn("github.event_name != 'pull_request'", report)
        self.assertIn("github.repository == 'stevyhacker/LokalBot'", report)
        self.assertIn('issues: write', report)
        unchecked = report.split('      - name: Open or update the unchecked-drift issue\n', 1)[1]
        self.assertIn("if: needs.model-drift.result == 'failure'", unchecked)
        self.assertIn('GH_REPO: ${{ github.repository }}', unchecked)
        self.assertIn('gh issue create', unchecked)

    def test_a_drift_run_without_the_key_is_a_notice_on_pull_requests_and_a_failure_elsewhere(self):
        nightly = (ROOT / '.github/workflows/nightly.yml').read_text()
        job = nightly.split('\n  model-drift:\n', 1)[1].split('\n  model-drift-report:\n', 1)[0]

        def key_step(key, event):
            return run_step(job, 'Check for the recording key', OPENROUTER_API_KEY=key, GITHUB_EVENT_NAME=event)

        for event in ['schedule', 'pull_request', 'workflow_dispatch']:
            with self.subTest(event=event):
                self.assertEqual(key_step('sk-or-fixture', event)[:2], (0, 'available=true'))
        code, output, printed = key_step('', 'pull_request')
        self.assertEqual((code, output), (0, 'available=false'))
        self.assertIn('::notice', printed)
        self.assertIn('was not checked', printed)
        for event in ['schedule', 'workflow_dispatch']:
            with self.subTest(event=event):
                code, output, printed = key_step('', event)
                self.assertNotEqual(code, 0)
                self.assertEqual(output, '')
                self.assertIn('::error', printed)

        for name in ['Record fresh responses', 'Compare with committed recordings']:
            step = job.split(f'      - name: {name}\n', 1)[1].split('      - ', 1)[0]
            self.assertIn("        if: steps.key.outputs.available == 'true'\n", step)
        self.assertLess(job.index('- name: Check for the recording key'), job.index('- name: Record fresh responses'))
        upload = job.split('actions/upload-artifact@', 1)[1].split('      - ', 1)[0]
        self.assertIn("steps.key.outputs.available == 'true'", upload)
        for line in nightly.splitlines():
            if line.strip().startswith('if:'):
                self.assertNotIn('secrets.', line)


class ReleaseBundleAndRegistryTests(unittest.TestCase):
    """A stable tag must get its MCP bundle and its registry entry with no repository setup."""

    def setUp(self):
        self.workflow = (ROOT / '.github/workflows/mcp-registry.yml').read_text()
        self.build_bundle = self.workflow.split('\n  build-bundle:\n', 1)[1].split('\n  bundle:\n', 1)[0]
        self.bundle = self.workflow.split('\n  bundle:\n', 1)[1].split('\n  publish:\n', 1)[0]

    def gate(self, tag, switch):
        """Runs the build-bundle job's first step as the runner would; returns (exit code, output)."""
        return run_step(self.build_bundle, 'Check the tag and the switch', TAG=tag, MCP_REGISTRY_PUBLISH=switch)[:2]

    def test_release_calls_the_job_for_every_stable_tag(self):
        release = (ROOT / '.github/workflows/release.yml').read_text()
        call = release.split('\n  mcp-registry:\n', 1)[1].split('\n\n', 1)[0]
        self.assertIn("if: github.repository == 'stevyhacker/LokalBot' && github.event_name == 'push' && !contains(github.ref_name, '-')", call)
        self.assertIn('needs: release', call)
        self.assertIn('uses: ./.github/workflows/mcp-registry.yml', call)
        self.assertIn('tag: ${{ github.ref_name }}', call)
        for grant in ['contents: write', 'id-token: write']:
            self.assertIn(grant, call)

    def test_the_bundle_is_attached_whatever_the_registry_switch_says(self):
        self.assertIn("    if: github.event_name != 'pull_request' && github.repository == 'stevyhacker/LokalBot'\n", self.build_bundle)
        self.assertIn('      contents: read\n', self.build_bundle)
        self.assertNotIn('contents: write', self.build_bundle)
        self.assertIn('./Scripts/release/build-mcpb.sh', self.build_bundle)
        self.assertIn("    if: github.event_name != 'pull_request' && github.repository == 'stevyhacker/LokalBot'\n", self.bundle)
        self.assertIn('    needs: build-bundle\n', self.bundle)
        self.assertIn('      contents: write\n', self.bundle)
        steps = self.bundle.split('    steps:\n', 1)[1]
        self.assertNotIn('build-mcpb.sh', steps)
        self.assertNotIn('npx ', steps)
        self.assertNotIn('npm ', steps)
        self.assertIn('gh release upload "$TAG"', steps)
        for block in (self.build_bundle, self.bundle):
            for line in block.splitlines():
                if line.strip().startswith('if:'):
                    self.assertNotIn('publish', line)
                    self.assertNotIn('MCP_REGISTRY_PUBLISH', line)

    def test_listing_is_on_until_the_variable_says_false(self):
        self.assertEqual(self.gate('v1.2.3', ''), (0, 'publish=true'))
        self.assertEqual(self.gate('v1.2.3', 'true'), (0, 'publish=true'))
        self.assertEqual(self.gate('v1.2.3', 'false'), (0, 'publish=false'))
        for tag in ['v1.2.3-beta.1', '1.2.3', 'master']:
            with self.subTest(tag=tag):
                code, output = self.gate(tag, '')
                self.assertNotEqual(code, 0)
                self.assertEqual(output, '')
        publish = self.workflow.split('\n  publish:\n', 1)[1].split('    steps:', 1)[0]
        self.assertIn('needs: bundle', publish)
        self.assertIn("if: needs.bundle.outputs.publish == 'true' && github.repository == 'stevyhacker/LokalBot'", publish)


class WorkdayBesideUnitTestsTests(unittest.TestCase):
    def test_workday_is_awaited_and_keeps_its_own_required_check(self):
        build = (ROOT / '.github/workflows/build.yml').read_text()
        tests = build.split('\n  tests:\n', 1)[1].split('\n  day-in-the-life:\n', 1)[0]
        self.assertIn('workday: ${{ steps.workday.outcome }}', tests)
        workday = tests.split('id: workday\n', 1)[1].split('      - name:', 1)[0]
        for setting in ['background: true', 'continue-on-error: true', 'timeout-minutes:']:
            self.assertIn(setting, workday)
        wait = tests.index('wait: [workday, audio-recovery, macos-helpers, pi-runtime]')
        self.assertLess(tests.index('Run unit tests without rebuilding'), wait)
        self.assertLess(wait, tests.index('Keep the failed library'))
        report = build.split('\n  day-in-the-life:\n', 1)[1]
        self.assertIn('name: Day in the life (macOS)', report)
        self.assertIn('runs-on: ubuntu-latest', report)
        self.assertIn('needs.tests.outputs.workday', report)


class CompilerCacheTests(unittest.TestCase):
    def setUp(self):
        self.original = Path.cwd()
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        os.chdir(self.temp.name)
        self.addCleanup(os.chdir, self.original)
        compiler.EVIDENCE.mkdir(parents=True)
        (compiler.EVIDENCE / 'cache-identity.json').write_text('{"toolchain": "pinned"}')
        compiler.CAS.mkdir(parents=True)
        (compiler.CAS / 'object').write_bytes(b'compiled input')
        compiler.seal()

    def test_valid_cache_and_incompatible_or_tampered_cache(self):
        self.assertTrue(compiler.validate())
        (compiler.CAS / 'object').write_bytes(b'tampered input')
        self.assertFalse(compiler.validate())
        self.assertFalse(compiler.CACHE.exists())

    def test_changed_toolchain_and_invalid_metadata_fall_back_cleanly(self):
        manifest = compiler.CACHE / 'manifest.json'
        for value in ['broken json', '{}', '{"identity": {"toolchain": "other"}}']:
            compiler.CACHE.mkdir(exist_ok=True)
            manifest.write_text(value)
            self.assertFalse(compiler.validate())
            self.assertFalse(compiler.CACHE.exists())

    def test_size_and_symlink_limits(self):
        with patch.object(compiler, 'LIMIT', 1):
            self.assertFalse(compiler.validate())
        compiler.CAS.mkdir(parents=True)
        (compiler.CAS / 'link').symlink_to('/etc/hosts')
        self.assertFalse(compiler.validate())

    def test_source_content_changes_cache_key_even_with_same_timestamp(self):
        source = Path('Source.swift')
        source.write_text('let answer = 1')
        stamp = source.stat().st_mtime_ns
        before = compiler.fingerprint([source])
        source.write_text('let answer = 2')
        os.utime(source, ns=(stamp, stamp))
        self.assertNotEqual(compiler.fingerprint([source]), before)

    def test_key_ignores_generated_ids_but_pins_configuration_generator_and_sources(self):
        paths = ['project.yml', 'Package.resolved', 'LokalBot/Fixture.swift',
                 'Scripts/test/ui-tests.sh', '.github/workflows/build.yml']
        for name in paths:
            path = Path(name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('original input')
        generated = Path('LokalBot.xcodeproj/project.pbxproj')
        generated.parent.mkdir()
        generated.write_text('copy phase IDs: first ordering')
        commands = {('git', 'ls-files', '-z'): '\0'.join(paths),
                    ('git', 'rev-parse', 'HEAD'): 'candidate',
                    ('xcodegen', '--version'): 'Version: 2.46.0',
                    ('xcodebuild', '-version'): 'Xcode 26.3',
                    ('xcrun', 'swiftc', '--version'): 'Swift 6.2.4',
                    ('xcrun', '--sdk', 'macosx', '--show-sdk-version'): '26.2',
                    ('xcrun', '--sdk', 'macosx', '--show-sdk-build-version'): '25C58',
                    ('uname', '-m'): 'arm64'}

        def prepare():
            with patch.object(compiler, 'output', side_effect=lambda *args: commands[args]), \
                    patch.object(compiler, 'emit') as emit, contextlib.redirect_stdout(io.StringIO()):
                compiler.prepare('ui')
                return emit.call_args.kwargs

        original = prepare()
        generated.write_text('copy phase IDs: equivalent second ordering')
        self.assertEqual(prepare(), original)
        Path('LokalBot/Fixture.swift').write_text('edited source')
        changed_source = prepare()
        self.assertEqual(changed_source['prefix'], original['prefix'])
        self.assertNotEqual(changed_source['key'], original['key'])
        for name in ['project.yml', 'Package.resolved', 'Scripts/test/ui-tests.sh', '.github/workflows/build.yml']:
            path = Path(name)
            path.write_text('changed configuration')
            self.assertNotEqual(prepare()['prefix'], original['prefix'])
            path.write_text('original input')
        for command in commands:
            if command[0] == 'git':
                continue
            old = commands[command]
            commands[command] = 'different toolchain or generator'
            self.assertNotEqual(prepare()['prefix'], original['prefix'])
            commands[command] = old

    def test_clean_build_discards_products_stamp_and_incremental_database(self):
        dd = Path('.build/dd/Build')
        dd.mkdir(parents=True)
        (dd / 'old-product').write_text('old')
        (dd.parent / 'ui-build.json').write_text('old')
        compiler.clean_products()
        self.assertFalse(dd.parent.exists())


class TimingTests(unittest.TestCase):
    def test_dependency_wait_is_not_runner_time_or_shard_queue(self):
        run = dict(id=42, run_attempt=2, name='UI Tests', head_sha='candidate',
                   html_url='https://example.invalid/run/42', event='workflow_dispatch',
                   conclusion='success', status='completed', run_started_at='2026-09-28T12:00:00Z')
        def job(id, name, start, end):
            return dict(id=id, name=name, started_at=f'2026-09-28T12:{start}:00Z',
                        completed_at=f'2026-09-28T12:{end}:00Z', conclusion='success',
                        labels=['macos-15'], runner_name='hosted', steps=[])
        jobs = [job(1, 'UI build (macOS)', '02', '10'),
                job(2, 'UI build and critical tests', '11', '16'),
                job(3, 'UI visual-1000x700', '12', '17')]
        result = timing.summarize(run, jobs)
        self.assertEqual([j['queue_seconds'] for j in result['jobs']], [120, 60, 120])
        self.assertEqual(result['wall_seconds'], 17 * 60)
        self.assertEqual(result['macos_runner_minutes'], 18)
        self.assertEqual(result['peak_macos_jobs'], 2)
        self.assertEqual(result['max_macos_queue_seconds'], 120)
        self.assertEqual(result['build_and_critical_seconds'], 16 * 60)
        gate = job(4, 'UI focused / comparison (macOS)', '18', '19')
        gate['labels'] = ['ubuntu-latest']
        result = timing.summarize(run, jobs + [gate])
        self.assertEqual(result['jobs'][-1]['queue_seconds'], 60)
        self.assertEqual(result['macos_runner_minutes'], 18)

    def test_incomplete_jobs_are_never_reported_as_complete(self):
        run = dict(id=42, run_attempt=1, name='Build', head_sha='candidate',
                   html_url='https://example.invalid/run/42', event='push', conclusion=None,
                   status='in_progress', run_started_at='2026-09-28T12:00:00Z')
        result = timing.summarize(run, [dict(id=1, name='xcodebuild (macOS)',
            started_at='2026-09-28T12:02:00Z', completed_at=None, labels=['macos-15'], runner_name='hosted', steps=[])])
        self.assertIsNone(result['wall_seconds'])
        self.assertIsNone(result['jobs'][0]['seconds'])
        self.assertEqual(result['macos_runner_minutes'], 0)
        run['event'] = 'pull_request'
        self.assertIsNone(timing.summarize(run, [])['checkout_sha'])
        cancelled = dict(id=2, name='xcodebuild (macOS)', started_at='2026-09-28T12:02:00Z',
                         completed_at='2026-09-28T12:10:00Z', labels=['macos-15'],
                         conclusion='cancelled', runner_name=None, steps=[])
        result = timing.summarize(run, [cancelled])
        self.assertEqual(result['macos_runner_minutes'], 0)
        self.assertEqual(result['peak_macos_jobs'], 0)
        self.assertIsNone(result['jobs'][0]['queue_seconds'])
        skipped = dict(cancelled, name='UI build and critical tests', conclusion='skipped')
        result = timing.summarize(dict(run, name='UI Tests'), [skipped])
        self.assertIsNone(result['build_and_critical_seconds'])


class TestArtifactTests(unittest.TestCase):
    def test_identity_ignores_only_runner_location_job_and_attempt(self):
        identity = dict(root='/producer', job='build', commit='sha', xcode='26.3', lock='hash',
                        architecture='arm64', signing='NO', run='42', attempt='1')
        with patch.object(products.stamp, 'identity', return_value=dict(identity)):
            actual = products.identity()
        self.assertEqual(set(actual), set(identity) - {'root', 'job', 'attempt'})

    def test_ui_products_may_run_on_an_older_toolchain_but_unit_products_may_not(self):
        built = dict(commit='sha', run='42', xcode='Xcode 26.4.1', sdk='26.4',
                     architecture='arm64', signing='NO', lock='dependencies')
        tested = dict(built, xcode='Xcode 26.3', sdk='26.2')
        self.assertTrue(products.matches(built, tested, 'ui'))
        self.assertFalse(products.matches(built, tested, 'unit'))
        for key in ['commit', 'run', 'architecture', 'signing', 'lock']:
            with self.subTest(key=key):
                self.assertFalse(products.matches(built, dict(tested, **{key: 'changed'}), 'ui'))

    def test_required_ui_gate_builds_and_tests_on_macos_26(self):
        workflow = (ROOT / '.github/workflows/ui-tests.yml').read_text()
        build = workflow.split('\n  build:\n', 1)[1].split('\n  build-smoke:\n', 1)[0]
        self.assertIn("runs-on: ${{ inputs.build_runner || 'macos-26' }}", build)
        self.assertIn("xcode-version: ${{ inputs.build_xcode || '26.4.1' }}", build)
        self.assertIn("xcode${{ inputs.build_xcode || '26.4.1' }}", build)
        for job in ['build-smoke', 'shards']:
            block = workflow.split(f'\n  {job}:\n', 1)[1].split('      - name: Verify and restore compiled UI tests', 1)[0]
            with self.subTest(job=job):
                self.assertIn("runs-on: ${{ inputs.runner || 'macos-26' }}", block)
                self.assertIn("xcode-version: ${{ inputs.xcode || '26.4.1' }}", block)
        macos15 = (ROOT / '.github/workflows/ui-tests-macos15.yml').read_text()
        self.assertIn('runner: macos-15', macos15)
        self.assertIn('xcode: "26.3"', macos15)
        self.assertIn('include_visual: ${{ inputs.include_visual }}', macos15)
        self.assertFalse((ROOT / '.github/workflows/ui-tests-macos26.yml').exists())

    def test_tar_round_trip_preserves_executables_and_rejects_stale_or_tampered_products(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            producer, consumer = root / 'producer', root / 'consumer'
            source = producer / '.build/dd/Build/Products'
            source.mkdir(parents=True)
            binary = source / 'Debug/Runner.app/Contents/MacOS/Runner'
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b'compiled executable')
            binary.chmod(0o755)
            (source / 'Fixture.xctestrun').write_bytes(plistlib.dumps({'path': str(binary)}))
            original = Path.cwd()
            identity = dict(commit='sha', run='42', xcode='26.3', sdk='26.2',
                            architecture='arm64', signing='NO', lock='dependencies')
            try:
                os.chdir(producer)
                with patch.object(products, 'identity', return_value=identity):
                    products.transfer('pack', 'unit')
                import shutil
                shutil.copytree(producer / '.build/transfer', consumer / '.build/transfer')
                os.chdir(consumer)
                for key in identity:
                    with patch.object(products, 'identity', return_value=dict(identity, **{key: 'changed'})):
                        with self.subTest(key=key), self.assertRaises(ValueError):
                            products.transfer('unpack', 'unit')
                self.assertFalse((consumer / '.build/dd').exists())
                with patch.object(products, 'identity', return_value=identity):
                    products.transfer('unpack', 'unit')
                restored = consumer / '.build/dd/Build/Products'
                self.assertTrue(os.access(restored / binary.relative_to(source), os.X_OK))
                self.assertEqual(plistlib.loads((restored / 'Fixture.xctestrun').read_bytes())['path'],
                                 '__TESTROOT__/Debug/Runner.app/Contents/MacOS/Runner')
                download = root / 'runner temp/test-products'
                shutil.move(consumer / '.build/transfer', download)
                with patch.object(products, 'identity', return_value=identity):
                    products.transfer('unpack', 'unit', str(download))
                    self.assertTrue(os.access(restored / binary.relative_to(source), os.X_OK))
                    (download / 'unit.tar').write_bytes(b'tampered')
                    with self.assertRaises(ValueError):
                        products.transfer('unpack', 'unit', str(download))
                shutil.move(download, consumer / '.build/transfer')
                with patch.object(products, 'identity', return_value=identity):
                    with self.assertRaises(ValueError):
                        products.transfer('unpack', 'unit')
            finally:
                os.chdir(original)

    def test_linux_wayland_live_job_runs_in_ubuntu_26_04_without_bumping_build_glibc(self):
        workflow = (ROOT / '.github/workflows/linux-windows.yml').read_text()
        pick = workflow.split('\n  pick:\n', 1)[1].split('\n  linux-wayland:\n', 1)[0]
        self.assertIn('linux=\'"ubuntu-24.04"\'', pick)
        self.assertIn('wayland: ${{ steps.wayland.outputs.run }}', pick)
        self.assertIn('LinuxWindows/crates/lokalbot-platform/*', pick)
        wayland = workflow.split('\n  linux-wayland:\n', 1)[1].split('\n  linux:\n', 1)[0]
        self.assertIn("if: needs.pick.outputs.wayland == 'true'", wayland)
        self.assertIn('runs-on: ubuntu-24.04', wayland)
        self.assertIn('key: linux-wayland-cargo-', wayland)
        self.assertIn('scripts/ci/wayland-live-tests.sh', wayland)
        linux = workflow.split('\n  linux:\n', 1)[1].split('\n  source:\n', 1)[0]
        self.assertIn('key: linux-cargo-', linux)
        script = (ROOT / 'LinuxWindows/scripts/ci/wayland-live-tests.sh').read_text()
        self.assertIn('ubuntu:26.04', script)
        self.assertIn('setcap -r /usr/bin/kwin_wayland', script)
        self.assertIn('kwin-common', script)
        self.assertIn('LANG=C.UTF-8', script)
        self.assertIn('live-kwin.sh', script)
        self.assertIn('live-sway.sh', script)
        sway = (ROOT / 'LinuxWindows/crates/lokalbot-platform/scripts/live-sway.sh').read_text()
        self.assertIn('--nocapture sway', sway)


if __name__ == '__main__':
    unittest.main()
