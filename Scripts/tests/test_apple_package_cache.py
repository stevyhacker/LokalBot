from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


class ApplePackageCacheTests(unittest.TestCase):
    def test_exact_package_hit_still_runs_the_builder_and_only_skips_cargo_restore(self):
        for kind in ('sync', 'infer', 'tinyasr'):
            action = (ROOT / f'.github/actions/lokalbot-{kind}/action.yml').read_text()
            package, cargo = action.split('    - name: Cache Rust build\n')
            self.assertIn('default: "false"', package)
            self.assertIn("if: inputs.cache-package == 'true'", package)
            self.assertLess(package.index(f'rm -rf Vendor/lokalbot-{kind}\n'),
                            package.index('uses: actions/cache@'))
            self.assertIn(f'path: Vendor/lokalbot-{kind}\n', package)
            self.assertNotIn('restore-keys:', package)
            key = next(line for line in package.splitlines() if 'key: swift-' in line)
            for value in ('runner.os', 'runner.arch', 'steps.toolchain.outputs.xcode',
                          'LinuxWindows/Cargo.lock', 'LinuxWindows/Cargo.toml', 'LinuxWindows/.cargo/**',
                          'LinuxWindows/rust-toolchain.toml', f'Scripts/build/build-{kind}-xcframework.sh'):
                self.assertIn(value, key)
            crates = ['lokalbot-sync']
            if kind == 'infer':
                script = (ROOT / 'Scripts/build/build-infer-xcframework.sh').read_text()
                crates = re.search(r'for crate in ([^;]+); do', script)[1].split()
            elif kind == 'tinyasr':
                crates = ['lokalbot-tinyasr-ffi']
            patterns = re.findall(r"'(LinuxWindows/crates/[^']+)/\*\*'", key)
            for crate in crates:
                self.assertTrue(any((ROOT / 'LinuxWindows/crates' / crate).match(pattern) for pattern in patterns), crate)
            restore, build = cargo.split('    - name: Build the Swift package\n')
            self.assertIn("if: steps.package.outputs.cache-hit != 'true'", restore)
            self.assertNotIn('if:', build)
            self.assertIn(f'bash Scripts/build/build-{kind}-xcframework.sh', build)

    def test_only_validation_workflows_opt_in(self):
        enabled = {path.stem: path.read_text().count('cache-package: "true"')
                   for path in (ROOT / '.github/workflows').glob('*.yml') if 'cache-package:' in path.read_text()}
        self.assertEqual(enabled, {'build': 3, 'ui-tests': 3, 'companion-ios': 1})

    def test_shared_cache_contains_only_native_runtimes(self):
        keys = set()
        for name in ('build', 'ui-tests', 'release', 'landing-demos'):
            with self.subTest(workflow=name):
                workflow = (ROOT / f'.github/workflows/{name}.yml').read_text()
                cache = workflow.split('      - name: Cache native vendors\n', 1)[1].split('\n      - ', 1)[0]
                paths, key = cache.split('path: ', 1)[1].split('key: ', 1)
                self.assertEqual(paths.split(), ['|', 'Vendor/llama-cpp', 'Vendor/sherpa-onnx'])
                self.assertNotIn('restore-keys:', cache)
                self.assertTrue(key.startswith('runtimes-v1-'))
                self.assertIn('Scripts/build/fetch-llama.sh', key)
                self.assertIn('Scripts/build/fetch-sherpa.sh', key)
                keys.add(key.splitlines()[0])
        self.assertEqual(len(keys), 1)

    def test_whole_vendor_cache_is_read_only_and_limited_to_validation_misses(self):
        readers = set()
        for path in (ROOT / '.github/workflows').glob('*.yml'):
            workflow = path.read_text()
            for step in workflow.split('\n      - '):
                if 'path: Vendor\n' not in step:
                    continue
                readers.add(path.stem)
                self.assertIn('uses: actions/cache/restore@', step)
                self.assertIn("if: steps.runtimes.outputs.cache-hit != 'true'", step)
                self.assertLess(workflow.index(step), workflow.index('      - name: Build lokalbot-sync'))
                self.assertLess(workflow.index(step), workflow.index('      - name: Build lokalbot-infer'))
                self.assertLess(workflow.index(step), workflow.index('      - name: Build lokalbot-tinyasr'))
        self.assertEqual(readers, {'build', 'ui-tests'})
