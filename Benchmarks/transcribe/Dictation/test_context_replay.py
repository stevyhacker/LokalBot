import copy
import json
import socket
import sys
import tempfile
import urllib.request
from pathlib import Path
import unittest
from context_replay import VARIANT_SETS, VARIANTS, contains, contains_exact, flags, replay_input, score, server_command, serving


class ReplayTests(unittest.TestCase):
    def setUp(self):
        self.corpus = json.loads(Path(__file__).with_name('context-cases.json').read_text())
        self.case = copy.deepcopy(next(c for c in self.corpus['cases'] if c['id'] == 'held-linked-reviewer'))
        self.runs = {name: [dict(id=self.case['id'], text='Neda', prompt='p', system='s', modelCalls=1, latencyMs=1,
                                memoryIDs=self.case['expectedMemoryIDs'] if name in ['both', 'all'] else [],
                                visibleIDs=['message'] if flags[0] else [], textReadIDs=['message'] if flags[0] else [])]
                     for name, flags in VARIANTS.items()}

    def testExtraServerArgumentsAreAppendedButCannotMoveTheServer(self):
        command = server_command('server', 'model.gguf', 8080, ['--spec-type', 'ngram-mod'])
        self.assertEqual(command[-2:], ['--spec-type', 'ngram-mod'])
        self.assertEqual(command[command.index('--host') + 1], '127.0.0.1')
        for moved in (['--host', '0.0.0.0'], ['--port=9'], ['-m', 'other.gguf'], ['--seed', '1'],
                      ['--api-key-file', 'key'], ['--api-key-file=key']):
            with self.assertRaises(ValueError):
                server_command('server', 'model.gguf', 8080, moved)

    def testAServerIsReadyInsideItsBlockAndStoppedAfter(self):
        with tempfile.TemporaryDirectory() as folder, open(Path(folder) / 'server.log', 'w') as log:
            (Path(folder) / 'health').write_text('ok')
            with socket.socket() as probe:
                probe.bind(('127.0.0.1', 0))
                port = probe.getsockname()[1]
            command = [sys.executable, '-m', 'http.server', str(port), '--bind', '127.0.0.1', '--directory', folder]
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with serving(command, f'http://127.0.0.1:{port}', log, opener, ready_seconds=60) as process:
                self.assertIsNone(process.poll())
            self.assertIsNotNone(process.poll())

    def testExpectedAnswersNeverEnterRuntimeCases(self):
        data = replay_input(self.corpus, [self.case], 'both')
        self.assertEqual(set(data['cases'][0]), {'id', 'speech', 'visible', 'transcribe'})
        self.assertNotIn('Neda', json.dumps(data['cases']))

    def testSourceSelectionDependsOnBothGrants(self):
        rows = score([self.case], self.runs)['cases']
        self.assertTrue(all(r['memorySelectionCorrect'] for r in rows))
        self.runs['visible'][0]['memoryIDs'] = self.case['expectedMemoryIDs']
        self.assertFalse(score([self.case], self.runs)['cases'][1]['memorySelectionCorrect'])

    def testMissingOrReorderedCasesAreRejected(self):
        self.runs['all'] = []
        with self.assertRaises(ValueError):
            score([self.case], self.runs)

    def testForbiddenReadsAndModelErrorsCannotPass(self):
        self.runs['both'][0].update(textReadIDs=['sidebar'], error='failure')
        row = score([self.case], self.runs)['cases'][3]
        self.assertFalse(row['correct'])
        self.assertEqual(row['forbiddenReads'], ['sidebar'])

    def testFactualMatchesUseCompleteWordsAndPreserveNegation(self):
        self.assertTrue(contains('It is in Baru.', 'Baru'))
        self.assertFalse(contains('Baruch', 'Baru'))
        self.assertFalse(contains('The date is confirmed.', 'not confirmed'))

    def testControlsComparePromptAsWellAsOutput(self):
        self.case['kind'] = 'control'
        self.runs['all'][0]['prompt'] = 'private fact'
        self.assertFalse(score([self.case], self.runs)['controls'][0]['unchanged'])

    def testTranscribeIsExactAndNeverCallsModel(self):
        self.case['transcribe'] = True
        for result in self.runs.values():
            result[0].update(text=self.case['speech'], memoryIDs=[], visibleIDs=[], textReadIDs=[], modelCalls=0)
        self.assertTrue(all(r['correct'] and r['modelCallsCorrect'] for r in score([self.case], self.runs)['cases']))
        self.runs['both'][0]['modelCalls'] = 1
        self.assertFalse(score([self.case], self.runs)['cases'][3]['modelCallsCorrect'])

    def testDirectComposeMustReadNoContextAndStillCallModel(self):
        self.case['contextEligible'] = False
        for result in self.runs.values():
            result[0].update(memoryIDs=[], visibleIDs=[], textReadIDs=[])
        report = score([self.case], self.runs)
        self.assertTrue(all(r['memorySelectionCorrect'] and r['visibleSelectionCorrect'] and r['modelCallsCorrect']
                            and not r['forbiddenReads'] for r in report['cases']))
        self.assertTrue(report['controls'][0]['unchanged'])
        self.runs['all'][0].update(memoryIDs=self.case['expectedMemoryIDs'], visibleIDs=['message'], textReadIDs=['message'])
        row = score([self.case], self.runs)['cases'][4]
        self.assertFalse(row['memorySelectionCorrect'])
        self.assertFalse(row['visibleSelectionCorrect'])
        self.assertEqual(row['forbiddenReads'], ['message'])

    def testEligibilityIsARequiredExternalReferenceLabel(self):
        self.case.pop('contextEligible')
        with self.assertRaises(ValueError):
            score([self.case], self.runs)


    def testWindowVariantsPassTheScreenFixtureAndPolicy(self):
        case = dict(self.case, screen={'appName': 'Slack', 'windowTitle': 'general', 'text': 'Dana: 18:40'})
        windowed = replay_input(self.corpus, [case], 'window-tail')
        self.assertTrue(windowed['useScreenContext'])
        self.assertEqual(windowed['windowTextPolicy'], {'limit': 2000, 'keepsEnd': True})
        self.assertIn('screen', windowed['cases'][0])
        self.assertNotIn('useScreenContext', replay_input(self.corpus, [case], 'all'))

    def testWordLockIsPassedOnlyWhenChosen(self):
        self.assertNotIn('wordLock', replay_input(self.corpus, [self.case], 'neither'))
        data = replay_input(self.corpus, [self.case], 'neither', word_lock='off')
        self.assertEqual(data['wordLock'], 'off')

    def testWindowIsReadForComposeAndNeverForTranscribeInWindowVariants(self):
        variants = VARIANT_SETS['full']
        def runs_for(case, reads):
            return {name: [dict(id=case['id'], text='Neda', prompt='p', system='s',
                                modelCalls=0 if case['transcribe'] else 1, latencyMs=1,
                                memoryIDs=case['expectedMemoryIDs'] if not case['transcribe'] and case['contextEligible'] and flags(name)[1] and flags(name)[0] else [],
                                visibleIDs=['message'] if not case['transcribe'] and case['contextEligible'] and flags(name)[0] else [],
                                textReadIDs=['message'] if not case['transcribe'] and case['contextEligible'] and flags(name)[0] else [],
                                screenReads=reads(name))] for name in variants}
        rows = score([self.case], runs_for(self.case, lambda name: 1 if flags(name)[3] else 0), variants)['cases']
        self.assertTrue(all(r['screenReadsCorrect'] for r in rows))
        rows = score([self.case], runs_for(self.case, lambda name: 1), variants)['cases']
        self.assertFalse(all(r['screenReadsCorrect'] for r in rows), 'grant off must not read the window')
        direct = dict(self.case, contextEligible=False)
        rows = score([direct], runs_for(direct, lambda name: 1 if flags(name)[3] else 0), variants)['cases']
        self.assertTrue(all(r['screenReadsCorrect'] for r in rows),
                        'direct speech in Compose reads the window for spelling terms when granted')
        transcribe = dict(self.case, contextEligible=False, transcribe=True)
        rows = score([transcribe], runs_for(transcribe, lambda name: 1 if flags(name)[3] else 0), variants)['cases']
        self.assertFalse(any(r['screenReadsCorrect'] for r in rows if flags(r['variant'])[3]),
                         'Transcribe must never read the window')

    def testScreenTermsCasesAllowSpellingFixesInWindowVariantsOnly(self):
        variants = VARIANT_SETS['full']
        case = dict(self.case, kind='screen-terms', contextEligible=False,
                    speech='send to Bogosavlevic', required=['Bogosavljević'], forbidden=['Bogosavlevic'])
        runs = {name: [dict(id=case['id'],
                            text='Send to Bogosavljević.' if flags(name)[3] else 'Send to Bogosavlevic.',
                            prompt='{"text":"send to Bogosavlevic"}',
                            system='sys+terms' if flags(name)[3] else 'sys',
                            modelCalls=1, latencyMs=1, memoryIDs=[], visibleIDs=[], textReadIDs=[],
                            screenReads=1 if flags(name)[3] else 0)] for name in variants}
        report = score([case], runs, variants)
        self.assertTrue(report['controls'][0]['unchanged'])
        runs['window'][0]['prompt'] = 'leaked window prose'
        self.assertFalse(score([case], runs, variants)['controls'][0]['unchanged'])

    def testScreenTermHoldoutRequiresTheSpellingShownOnScreen(self):
        corpus = json.loads(Path(__file__).with_name('context-screen-terms-v1.json').read_text())
        cases = {case['id']: case for case in corpus['cases'] if case['kind'] == 'screen-terms'}
        samples = {
            'st-slavic-surname': ('Bogosavljević', 'Send the diff to Bogosavljević before 5.'),
            'st-camelcase-symbol': ('CotypingWindowText', 'Reuse CotypingWindowText for dictation.'),
            'st-filename-extension': ('settings.rs', 'Check settings.rs for the default flag.'),
            'st-proper-name-chat': ('Nadja', 'I pinged Nadja about the release notes.'),
            'st-brand-casing': ('LokalBot', 'LokalBot keeps everything on device.'),
            'st-acronym': ('GPUI', 'The Linux app renders with GPUI.'),
            'st-hyphenated-binary': ('llama-server', 'Restart llama-server after changing the context size.'),
            'st-surname-spelling': ('Kowalski', 'Credit Kowalski for the animation timing.'),
        }
        for key, (term, expected) in samples.items():
            with self.subTest(case=key):
                case = cases[key]
                base = dict(id=key, text=case['speech'], prompt=case['speech'], system='cleanup',
                            modelCalls=1, latencyMs=1, memoryIDs=[], visibleIDs=[], textReadIDs=[], screenReads=0)
                wrong = expected.replace(term, term.lower() if term != term.lower() else term.upper())
                runs = {'neither': [base], 'window': [dict(base, text=wrong, screenReads=1)]}
                self.assertFalse(score([case], runs, list(runs))['cases'][1]['correct'])
                runs['window'][0]['text'] = expected
                self.assertTrue(score([case], runs, list(runs))['cases'][1]['correct'])
                self.assertNotIn('requiredExact', replay_input(corpus, [case], 'window')['cases'][0])

    def testExactSpellingNormalizesUnicodeAndKeepsWordBoundaries(self):
        self.assertTrue(contains_exact('Send it to Bogosavljevic\u0301.', 'Bogosavljević'))
        self.assertFalse(contains_exact('LokalBotPro', 'LokalBot'))
        self.assertFalse(contains_exact('LokalBot_ID', 'LokalBot'))
        self.assertFalse(contains_exact('Use settingsXrs.', 'settings.rs'))
        self.assertFalse(contains_exact('Use settings rs.', 'settings.rs'))
        self.assertTrue(contains('The MEETING was moved.', 'meeting'))

    def testRequiredExactRejectsUnhyphenatedSpokenForm(self):
        case = dict(self.case, kind='screen-terms', contextEligible=False,
                    speech='restart llama server after changing the context size',
                    required=['llama-server'], requiredExact=['llama-server'], forbidden=[])
        runs = {name: [dict(id=case['id'],
                            text='Restart llama-server after changing the context size.' if flags(name)[3]
                            else 'Restart llama server after changing the context size.',
                            prompt='{"text":"restart llama server"}',
                            system='sys+terms' if flags(name)[3] else 'sys',
                            modelCalls=1, latencyMs=1, memoryIDs=[], visibleIDs=[], textReadIDs=[],
                            screenReads=1 if flags(name)[3] else 0)] for name in VARIANT_SETS['full']}
        report = score([case], runs, VARIANT_SETS['full'])
        by_variant = {row['variant']: row['correct'] for row in report['cases']}
        self.assertFalse(by_variant['neither'])
        self.assertTrue(by_variant['window'])


if __name__ == '__main__':
    unittest.main()
