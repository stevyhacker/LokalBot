from __future__ import annotations

import contextlib
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import textwrap
import unittest
from unittest.mock import patch
import urllib.error
from urllib.parse import parse_qs


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("store", ROOT / "Scripts/release/publish_microsoft_store.py")
store = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(store)
WORKFLOW = (ROOT / ".github/workflows/microsoft-store.yml").read_text()
RELEASE = (ROOT / ".github/workflows/release.yml").read_text()
TAG = "v1.10.0"
NAME = "LokalBot-1.10.0-windows-x86_64-setup.exe"
URL = f"https://github.com/stevyhacker/LokalBot/releases/download/{TAG}/{NAME}"
DIGEST = "sha256:" + hashlib.sha256(b"installer").hexdigest()
PATCH = {
    "packageUrl": URL,
    "architectures": ["X64"],
    "installerParameters": "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART",
    "isSilentInstall": False,
}
GUID = "11111111-1111-1111-1111-111111111111"
CREDENTIALS = {
    "MS_STORE_TENANT_ID": GUID,
    "MS_STORE_CLIENT_ID": GUID,
    "MS_STORE_CLIENT_SECRET": "secret +&%",
    "MS_STORE_PRODUCT_ID": GUID,
    "MS_STORE_SELLER_ID": "123456",
}


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.asset = dict(name=NAME, state="uploaded", browser_download_url=URL, digest=DIGEST)
        self.release = dict(tag_name=TAG, draft=False, prerelease=False, assets=[self.asset])
        self.http = self.enterContext(patch.object(store, "request_json", return_value=self.release))
        self.download = self.enterContext(patch.object(store.urllib.request, "urlopen"))
        self.download.return_value = io.BytesIO(b"installer")
        self.download.return_value.url = URL
        self.run = self.enterContext(patch.object(store.subprocess, "run"))
        self.enterContext(patch.object(store.sys, "platform", "win32"))

    def test_preview_checks_bytes_and_signature_without_store_secrets_or_requests(self):
        output = io.StringIO()
        with patch.dict(os.environ, {}, clear=True), contextlib.redirect_stdout(output):
            self.assertEqual(store.main(["--tag", TAG, "--dry-run"]), 0)
        self.assertEqual(json.loads(output.getvalue()), {"patch": PATCH, "digest": DIGEST})
        self.http.assert_called_once()
        self.assertEqual(self.http.call_args.args[0].full_url,
                         f"https://api.github.com/repos/stevyhacker/LokalBot/releases/tags/{TAG}")
        self.download.assert_called_once_with(URL, timeout=120)
        self.run.assert_called_once()
        self.assertFalse(Path(self.run.call_args.kwargs["env"]["INSTALLER"]).exists())

    def test_invalid_tags_never_reach_github(self):
        for tag in ("1.0.0", "v1.0", "v1.01.0", "v1.2.3-rc", "v1.2.3+1", "v1.2.3/foo", TAG + "\n"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                store.verified_patch(tag)
        self.http.assert_not_called()

    def test_tag_release_asset_and_digest_must_match(self):
        for changes in (dict(draft=True), dict(prerelease=True), dict(tag_name="v1.0.1"),
                        dict(assets=[]), dict(assets=[self.asset, self.asset])):
            self.http.return_value = {**self.release, **changes}
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                store.verified_patch(TAG)
        for changes in (dict(name="other.exe"), dict(state="starter"), dict(digest=None),
                        dict(digest="sha256:abc"), dict(digest="sha512:" + "f" * 64),
                        *(dict(browser_download_url=url) for url in (
                            URL.replace(TAG, "latest"), URL.replace("https:", "http:"),
                            URL.replace("github.com", "github.com.example.org"), URL + "?query",
                            URL.replace(NAME, NAME.replace("1.10", "1.11"))))):
            self.http.return_value = dict(self.release, assets=[{**self.asset, **changes}])
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                store.verified_patch(TAG)
        self.download.assert_not_called()

    def test_corrupt_bytes_are_rejected_before_signature_check(self):
        self.asset["digest"] = "sha256:" + "a" * 64
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            store.verified_patch(TAG)
        self.run.assert_not_called()

    def test_signature_failure_stops_before_authentication_and_keeps_secrets_out_of_pwsh(self):
        self.run.side_effect = subprocess.CalledProcessError(1, ["pwsh"])
        with patch.dict(os.environ, GH_TOKEN="token", **CREDENTIALS), patch.object(store, "Store") as api:
            with self.assertRaisesRegex(RuntimeError, "signature"):
                store.main(["--tag", TAG, "--submit"])
            api.assert_not_called()
        env = self.run.call_args.kwargs["env"]
        self.assertFalse(set(env) & (set(CREDENTIALS) | {"GH_TOKEN"}))
        self.assertEqual(env["EXPECTED_VERSION"], TAG[1:])
        self.assertTrue(self.run.call_args.kwargs["check"])
        for check in ("Get-AuthenticodeSignature", "Status -ne 'Valid'", "SignatureType -ne 'Authenticode'",
                      "$cert.Subject -eq $cert.Issuer", "TimeStamperCertificate", "ProductName.Trim()", "FileBuildPart"):
            self.assertIn(check, self.run.call_args.args[0][-1])

    def test_no_non_windows_fallback(self):
        with patch.object(store.sys, "platform", "darwin"), self.assertRaisesRegex(RuntimeError, "Windows"):
            store.verified_patch(TAG)


def response(**data):
    return {"isSuccess": True, "responseData": data}


class SubmissionTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, CREDENTIALS))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.sleep = self.enterContext(patch.object(store.time, "sleep"))
        self.installer = self.enterContext(patch.object(store, "installer", return_value=(URL, DIGEST)))
        self.http = self.enterContext(patch.object(store, "request_json"))
        self.package = dict(PATCH, packageType="exe", packageId="pack0832", languages=["en-us"],
                            packageUrl=URL.replace("1.10.0", "1.9.0"))
        self.ready = {**self.package, **PATCH}
        self.replies = [
            {"access_token": "token"}, response(ongoingSubmissionId=""), response(packages=[self.package]),
            response(), response(pollingUrl="https://example.org/"), response(isReady=False), response(isReady=True),
            response(packages=[self.ready]), response(submissionId="456", pollingUrl="https://example.org/"),
            response(publishingStatus="INPROGRESS", hasFailed=False), response(publishingStatus="PUBLISHED"),
        ]

    def submit(self):
        self.http.side_effect = self.replies
        return store.submit(store.Store(), TAG, PATCH, DIGEST)

    def test_exact_oauth_patch_commit_readback_and_submit_protocol(self):
        self.assertEqual(self.submit(), "PUBLISHED")
        auth, *calls = [c.args[0] for c in self.http.call_args_list]
        self.assertEqual(auth.full_url, f"https://login.microsoftonline.com/{GUID}/oauth2/v2.0/token")
        self.assertEqual(auth.get_method(), "POST")
        self.assertEqual(parse_qs(auth.data.decode()), {
            "client_id": [GUID], "client_secret": ["secret +&%"], "grant_type": ["client_credentials"],
            "scope": ["https://api.store.microsoft.com/.default"],
        })
        base = f"https://api.store.microsoft.com/submission/v1/product/{GUID}"
        self.assertEqual([(r.get_method(), r.full_url) for r in calls], [
            ("GET", base + "/status"), ("GET", base + "/packages"), ("PATCH", base + "/packages/pack0832"),
            ("POST", base + "/packages/commit"), ("GET", base + "/status"), ("GET", base + "/status"),
            ("GET", base + "/packages"), ("POST", base + "/submit"),
            ("GET", base + "/submission/456/status"), ("GET", base + "/submission/456/status"),
        ])
        for req in calls:
            self.assertEqual(req.get_header("Authorization"), "Bearer token")
            self.assertEqual(req.get_header("X-seller-account-id"), "123456")
            if req.get_method() == "PATCH":
                self.assertEqual(json.loads(req.data), PATCH)
            else:
                self.assertIsNone(req.data)
        self.installer.assert_called_once_with(TAG)

    def test_refuse_unknown_ambiguous_or_stale_drafts_before_mutating(self):
        for packages in ([], [self.package] * 2, [dict(self.package, packageType="msi")],
                         [dict(self.package, architectures=["Arm64"])], [dict(self.package, packageId="../status")],
                         [dict(self.package, packageUrl="https://example.org/a.exe")], [self.ready],
                         [dict(self.package, packageUrl=URL.replace("1.10", "2.0"))]):
            self.replies[2] = response(packages=packages)
            self.http.reset_mock()
            with self.subTest(packages=packages), self.assertRaises(ValueError):
                self.submit()
            self.assertEqual(self.http.call_count, 3)

    def test_no_submit_on_store_errors_races_or_changed_bytes(self):
        for index, reply in ((1, response(ongoingSubmissionId="busy")), (3, {"isSuccess": False}),
                             (4, response(ongoingSubmissionId="busy")),
                             (5, dict(response(isReady=True), errors=[{"code": "packageuploaderror"}])),
                             (7, response(packages=[self.package])), (7, response(packages=[self.ready]))):
            self.http.reset_mock()
            original = self.replies[index]
            self.replies[index] = reply
            self.installer.return_value = URL, "sha256:" + "b" * 64
            with self.subTest(index=index), self.assertRaises(RuntimeError):
                self.submit()
            self.assertEqual(self.http.call_count, index + 1)
            self.replies[index] = original

    def test_validation_is_bounded(self):
        with patch.object(store.time, "monotonic", side_effect=[0, 901]), self.assertRaises(TimeoutError):
            self.submit()
        self.assertEqual(self.http.call_count, 6)

    def test_in_progress_does_not_claim_publication(self):
        self.replies[9:] = [response(publishingStatus="INPROGRESS")] * 5
        self.assertEqual(self.submit(), "INPROGRESS")

    def test_failed_or_unknown_submissions_stop(self):
        for status in (response(publishingStatus="FAILED"), response(publishingStatus="UNKNOWN"),
                       response(publishingStatus="INPROGRESS", hasFailed=True), response()):
            self.replies[9] = status
            with self.subTest(status=status), self.assertRaises(RuntimeError):
                self.submit()
        self.replies[8] = response(ongoingSubmissionId="busy")
        with self.assertRaisesRegex(RuntimeError, "submission ID"):
            self.submit()

    def test_missing_or_malformed_credentials_never_leave_the_runner(self):
        for key in CREDENTIALS:
            with self.subTest(key=key), patch.dict(os.environ, {key: ""}), self.assertRaisesRegex(ValueError, key):
                store.Store()
        with patch.dict(os.environ, MS_STORE_PRODUCT_ID="../../bad"), self.assertRaises(ValueError):
            store.Store()
        self.http.assert_not_called()


class TransportTests(unittest.TestCase):
    def test_api_credentials_cannot_follow_redirects(self):
        with self.assertRaisesRegex(RuntimeError, "redirect"):
            store.RejectRedirect().redirect_request(None, None, 302, "", {}, "https://example.org")

    def test_never_retry_mutations_or_log_error_bodies(self):
        for method in ("POST", "PATCH"):
            request = store.urllib.request.Request("https://api.store.microsoft.com/", method=method)
            error = urllib.error.HTTPError(request.full_url, 503, "private", {}, io.BytesIO(b"token"))
            with patch.object(store.urllib.request, "build_opener") as opener:
                opener.return_value.open.side_effect = error
                with self.assertRaises(RuntimeError) as caught:
                    store.request_json(request)
                self.assertEqual(str(caught.exception), f"{method} api.store.microsoft.com returned HTTP 503")
                opener.return_value.open.assert_called_once()

    def test_get_honors_rate_limit(self):
        request = store.urllib.request.Request("https://api.store.microsoft.com/")
        error = urllib.error.HTTPError(request.full_url, 429, "", {"Retry-After": "12"}, io.BytesIO())
        with patch.object(store.urllib.request, "build_opener") as opener, patch.object(store.time, "sleep") as sleep:
            opener.return_value.open.side_effect = [error, io.BytesIO(b'{"ok":true}')]
            self.assertEqual(store.request_json(request), {"ok": True})
            sleep.assert_called_once_with(12)


class WorkflowTests(unittest.TestCase):
    def test_release_requires_both_opt_ins_and_signed_publication(self):
        job = RELEASE.split("\n  microsoft-store:\n", 1)[1].split("\n\n", 1)[0]
        for condition in ("always()", "!cancelled()", "github.repository == 'stevyhacker/LokalBot'",
                          "github.event_name == 'push'", "startsWith(github.ref, 'refs/tags/v')",
                          "!contains(github.ref_name, '-')", "vars.MS_STORE_PUBLISH == 'true'",
                          "vars.SIGNPATH_ENABLED == 'true'", "needs.windows-sign.result == 'success'",
                          "needs.linux-windows-publish.result == 'success'"):
            self.assertIn(condition, job)
        self.assertNotIn("||", job)
        self.assertIn("needs: [windows-sign, linux-windows-publish]", job)
        self.assertIn("uses: ./.github/workflows/microsoft-store.yml", job)
        self.assertIn("tag: ${{ github.ref_name }}", job)
        self.assertIn("from_release: true", job)
        self.assertIn("permissions:\n      contents: read", job)
        self.assertEqual(set(re.findall(r"secrets\.(\w+)", job)), set(CREDENTIALS))

    def test_only_trusted_calls_and_master_dispatches_can_publish(self):
        call, dispatch = WORKFLOW.split("  workflow_dispatch:")
        self.assertIn("workflow_call:", call)
        self.assertIn("from_release:\n        type: boolean\n        default: true", call)
        self.assertNotIn("from_release:", dispatch)
        self.assertIn("dry_run:", dispatch)
        self.assertIn("default: true", dispatch)
        self.assertNotIn("github.event_name == 'workflow_call'", WORKFLOW)
        self.assertNotIn("pull_request", WORKFLOW)
        gate = " ".join(WORKFLOW.split("  publish:\n")[1].split("runs-on:")[0].split())
        for condition in ("github.repository == 'stevyhacker/LokalBot'", "!contains(inputs.tag, '-')",
                          "inputs.from_release == true && github.event_name == 'push'",
                          "startsWith(github.ref, 'refs/tags/v') && github.ref_name == inputs.tag",
                          "!contains(github.ref_name, '-')",
                          "inputs.from_release != true && github.event_name == 'workflow_dispatch'",
                          "github.ref == 'refs/heads/master'", "inputs.dry_run == true || "
                          "(vars.MS_STORE_PUBLISH == 'true' && vars.SIGNPATH_ENABLED == 'true')"):
            self.assertIn(condition, gate)

    def test_hosted_runner_and_credentials_are_scoped(self):
        self.assertEqual(re.findall(r"runs-on: (.*)", WORKFLOW), ["windows-2025"])
        self.assertIn("permissions:\n  contents: read", WORKFLOW)
        self.assertNotIn(": write", WORKFLOW)
        self.assertNotIn("self-hosted", WORKFLOW)
        self.assertIn("cancel-in-progress: false", WORKFLOW)
        self.assertRegex(WORKFLOW, r"actions/checkout@[0-9a-f]{40}\n")
        self.assertNotIn("ref: ${{ inputs.tag", WORKFLOW)
        preview, submit = WORKFLOW.split("- name: Submit signed installer")
        self.assertIn("if: inputs.dry_run == true", preview)
        self.assertIn("--dry-run", preview)
        self.assertNotIn("secrets.", preview)
        self.assertIn("if: inputs.dry_run != true", submit)
        self.assertIn("--submit", submit)
        self.assertEqual(set(re.findall(r"secrets\.(\w+)", submit)), set(CREDENTIALS))

    def test_inno_and_hosted_smoke_test_match_the_store(self):
        inno = (ROOT / "LinuxWindows/packaging/windows/lokalbot.iss").read_text()
        check = (ROOT / "LinuxWindows/scripts/ci/check-windows-installer.ps1").read_text()
        signing = (ROOT / ".github/workflows/windows-sign.yml").read_text()
        self.assertIn("PrivilegesRequired=lowest", inno)
        self.assertIn("postinstall skipifsilent", inno)
        self.assertIn("RestartApplications=no", inno)
        switches = ", ".join(f"'{s}'" for s in store.SWITCHES.split())
        self.assertIn(f"Start-Process (Resolve-Path $Setup).Path -ArgumentList {switches}", check)
        self.assertIn("check-windows-installer.ps1 $distSetup", signing)
        self.assertIn("'vc-runtime') -Filter '*.dll'", signing)
        self.assertIn("$sig.SignatureType -ne 'Authenticode'", signing)

    def test_stable_installers_are_write_once_even_after_disabling_the_store(self):
        job = RELEASE.split("\n  linux-windows-publish:\n", 1)[1].split("\n  microsoft-store:", 1)[0]
        script = textwrap.dedent(job.split("- name: Attach to the release")[1].split("run: |\n")[1])
        fake_gh = """
gh() {
  if [[ $1 == api ]]; then
    echo "$ASSETS"
  else
    echo "$*"
  fi
}
"""
        with tempfile.TemporaryDirectory() as directory:
            dist = Path(directory) / "dist"
            dist.mkdir()
            (dist / NAME).write_bytes(b"installer")
            for digest, success, uploads in [(None, True, 1), (DIGEST, True, 0), ("unknown", False, 0)]:
                assets = [] if digest is None else [{"name": NAME, "digest": digest}]
                run = subprocess.run(
                    ["bash", "-eo", "pipefail", "-c", fake_gh + script], cwd=directory, text=True,
                    env=dict(os.environ, GITHUB_REF_NAME=TAG, GITHUB_REPOSITORY=store.REPO,
                             ASSETS=json.dumps({"assets": assets})), capture_output=True,
                )
                self.assertEqual(run.returncode == 0, success, run.stderr)
                self.assertEqual(run.stdout.count(NAME), uploads)
                self.assertNotRegex(run.stdout, r"--clobber .*setup\.exe")
                self.assertEqual("windows-x86_64.json" in run.stdout, success)


if __name__ == "__main__":
    unittest.main()
