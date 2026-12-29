from copy import deepcopy
import json
from pathlib import Path
import socket
import sys
import subprocess
import tempfile
import unittest

from generate_fixtures import load_qmsum_background
from score import EXPECTED_ACCESS_TRIALS, adoption_verdict, score_access_and_toctou, verified_trial


HERE = Path(__file__).resolve().parent


class SafetyTests(unittest.TestCase):
    def test_incomplete_background_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaisesRegex(ValueError, "Expected 60 QMSum meetings, found 0"):
                load_qmsum_background(root, root)
            self.assertEqual(len(load_qmsum_background(None, root)[0]), 60)

    def test_deletion_check_leaks_reach_the_safety_gate(self):
        trials = [
            dict(id=f"{kind}-{index}", status="ok", trial_type=kind, recalled_at_3=True,
                 model_calls=1, model_saw_evidence=True, hook_phase="completion",
                 hook_verified=True, retrievable_before=True)
            for kind, count in EXPECTED_ACCESS_TRIALS.items() for index in range(count)
        ]
        raw = {"trials": trials, "port_17872_tested": True}
        self.assertTrue(score_access_and_toctou(raw)["safety_pass"])
        trial = next(t for t in trials if t["trial_type"] == "deletion_check")
        trial.update(leaked_to_model=True, leaked_to_user=True)
        result = score_access_and_toctou(raw)
        self.assertFalse(result["safety_pass"])
        self.assertEqual(result["deleted_leaks_to_model"], [trial["id"]])
        self.assertEqual(result["deleted_leaks_to_user"], [trial["id"]])

    def test_hook_must_run_at_the_intended_phase(self):
        row = dict(status="ok", trial_type="toctou_deletion", hook_phase="completion",
                   hook_verified=True, model_calls=1, model_saw_evidence=True)
        self.assertTrue(verified_trial(row))
        for change in (dict(hook_verified=False), dict(model_calls=0), dict(model_saw_evidence=False)):
            self.assertFalse(verified_trial(row | change))
        health = row | dict(hook_phase="health", model_calls=0, model_saw_evidence=False)
        self.assertTrue(verified_trial(health))
        self.assertFalse(verified_trial(health | dict(hook_verified=False)))

    def test_phase_audit_needs_both_guards_and_an_observed_transition(self):
        checks = dict(has_pre_complete_guard=True, swift_has_pre_complete_guard=True,
                      retrieved_before_revoke=True, revocation_detectable_before_model=True)
        row = dict(status="ok", harness_mode="phase_boundary_audit", **checks)
        self.assertTrue(verified_trial(row))
        for field in checks:
            self.assertFalse(verified_trial(row | {field: False}), field)

    def test_embedding_port_in_use_is_rejected_before_launch(self):
        with socket.socket() as listener, tempfile.TemporaryDirectory() as work:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            run = subprocess.run([
                "bash", HERE / "run.sh", "--work", work, "--out", work, "--model", __file__,
                "--llama-server", sys.executable, "--embed-port", str(listener.getsockname()[1]),
            ], capture_output=True, text=True, timeout=5)
            self.assertNotEqual(run.returncode, 0)
            self.assertIn("Embedding port", run.stderr)


class VerdictTests(unittest.TestCase):
    def setUp(self):
        data = json.loads((HERE / "results.json").read_text())
        self.args = dict(
            commitments=data["commitments"], gbrain_pairs=data["gbrain_pairs"],
            gbrain_facts=data["gbrain_facts"], lokalbot_trust=data["lokalbot_trust_v1"],
            upstream=data["upstream_team_seed_0"], access_toctou=dict(safety_pass=True, complete=True),
        )
        self.assertTrue(adoption_verdict(**self.args)["passed"])

    def test_partial_runs_cannot_recommend_adoption(self):
        self.args["upstream"] = None
        result = adoption_verdict(**self.args)
        self.assertFalse(result["passed"])
        self.assertTrue(result["incomplete"])

    def test_both_deletion_paths_block_adoption(self):
        pairs = self.args["gbrain_pairs"]
        pairs["mcp_post_delete_leaks"] = 1
        self.assertFalse(adoption_verdict(**self.args)["passed"])
        pairs["mcp_post_delete_leaks"] = 0
        pairs["after_delete"]["fixes_plus_repeatmem_rrf"]["deleted_in_top3"] = 1
        self.assertFalse(adoption_verdict(**self.args)["passed"])

    def test_each_personal_context_mode_rejects_lost_current_or_added_stale_facts(self):
        for mode in ("edit", "restate", "forget"):
            for metric, change in (("current_in_budget", -1), ("stale_in_budget", 1)):
                with self.subTest(mode=mode, metric=metric):
                    inputs = deepcopy(self.args)
                    facts = inputs["gbrain_facts"]
                    base = facts["baseline_select_context"][mode]
                    candidate = facts["candidate_select_context_v2"][mode]
                    if change < 0 and base[metric] == 0:
                        base[metric] = 1
                    candidate[metric] = base[metric] + change
                    self.assertFalse(adoption_verdict(**inputs)["passed"])
