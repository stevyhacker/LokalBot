from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request


REPO = "stevyhacker/LokalBot"
DOWNLOAD = f"https://github.com/{REPO}/releases/download"
STORE = "https://api.store.microsoft.com"
SWITCHES = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"
VERSION = r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
GUID = r"[0-9a-fA-F]{8}-(?:[0-9a-fA-F]{4}-){3}[0-9a-fA-F]{12}"
VERIFY = r"""
$ErrorActionPreference = 'Stop'
$sig = Get-AuthenticodeSignature -LiteralPath $env:INSTALLER
$cert = $sig.SignerCertificate
if ($sig.Status -ne 'Valid' -or $sig.SignatureType -ne 'Authenticode' -or
    !$cert -or $cert.Subject -eq $cert.Issuer -or !$sig.TimeStamperCertificate) {
    throw "Expected a trusted, timestamped Authenticode signature (status: $($sig.Status))"
}
$info = (Get-Item -LiteralPath $env:INSTALLER).VersionInfo
$version = "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart)"
if ($info.ProductName.Trim() -ne 'LokalBot' -or $version -ne $env:EXPECTED_VERSION -or $info.FilePrivatePart -ne 0) {
    throw "Expected LokalBot $env:EXPECTED_VERSION in the signed installer version resource"
}
"""


class RejectRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise RuntimeError("Unexpected redirect from API")


def request_json(request: urllib.request.Request) -> dict:
    for attempt in range(4):
        try:
            with urllib.request.build_opener(RejectRedirect).open(request, timeout=60) as response:
                result = json.load(response)
                if not isinstance(result, dict):
                    raise RuntimeError("Invalid API response")
                return result
        except urllib.error.HTTPError as error:
            if request.get_method() == "GET" and error.code in (429, 500, 502, 503, 504) and attempt < 3:
                delay = error.headers.get("Retry-After", str(5 * (attempt + 1)))
                if delay.isdecimal() and int(delay) <= 60:
                    time.sleep(int(delay))
                    continue
            raise RuntimeError(f"{request.get_method()} {request.host} returned HTTP {error.code}") from None


def installer(tag: str) -> tuple[str, str]:
    if not re.fullmatch("v" + VERSION, tag):
        raise ValueError("Expected a stable vX.Y.Z tag")
    request = urllib.request.Request(f"https://api.github.com/repos/{REPO}/releases/tags/{tag}")
    if os.environ.get("GH_TOKEN"):
        request.add_header("Authorization", "Bearer " + os.environ["GH_TOKEN"])
    release = request_json(request)
    if release.get("tag_name") != tag or release.get("draft") is not False or release.get("prerelease") is not False:
        raise ValueError("Expected a published stable GitHub Release for this tag")
    name = f"LokalBot-{tag[1:]}-windows-x86_64-setup.exe"
    assets = [asset for asset in release["assets"] if asset["name"] == name]
    if len(assets) != 1 or assets[0].get("state") != "uploaded":
        raise ValueError(f"Expected one uploaded release asset named {name}")
    asset = assets[0]
    url = asset.get("browser_download_url")
    digest = asset.get("digest") or ""
    if url != f"{DOWNLOAD}/{tag}/{name}" or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        raise ValueError("Unexpected GitHub Release installer URL or SHA-256")
    return url, digest


def verify_signature(path: Path, version: str) -> None:
    if sys.platform != "win32":
        raise RuntimeError("Authenticode verification requires Windows")
    env = {k: v for k, v in os.environ.items() if not k.startswith("MS_STORE_") and k != "GH_TOKEN"}
    env.update(INSTALLER=str(path), EXPECTED_VERSION=version)
    try:
        subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-Command", VERIFY], env=env, check=True, timeout=120)
    except subprocess.SubprocessError:
        raise RuntimeError("Windows refused the installer signature or version") from None


def verified_patch(tag: str) -> tuple[dict, str]:
    url, digest = installer(tag)
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / url.rsplit("/", 1)[1]
        sha = hashlib.sha256()
        with urllib.request.urlopen(url, timeout=120) as response, path.open("wb") as output:
            if urllib.parse.urlsplit(response.url).scheme != "https":
                raise ValueError("Installer download requires HTTPS")
            while chunk := response.read(1024 * 1024):
                sha.update(chunk)
                output.write(chunk)
        if "sha256:" + sha.hexdigest() != digest:
            raise ValueError("Downloaded installer does not match GitHub's SHA-256")
        verify_signature(path, tag[1:])
    return {
        "packageUrl": url,
        "architectures": ["X64"],
        "isSilentInstall": False,
        "installerParameters": SWITCHES,
    }, digest


def credential(name: str, pattern: str = r".+") -> str:
    key = "MS_STORE_" + name
    value = os.environ.get(key, "")
    if not re.fullmatch(pattern, value):
        raise ValueError(f"Missing or invalid {key}")
    return value


class Store:
    def __init__(self):
        tenant = credential("TENANT_ID", GUID)
        product = credential("PRODUCT_ID", GUID)
        seller = credential("SELLER_ID", r"[0-9]+")
        form = urllib.parse.urlencode({
            "grant_type": "client_credentials",
            "client_id": credential("CLIENT_ID", GUID),
            "client_secret": credential("CLIENT_SECRET"),
            "scope": STORE + "/.default",
        })
        auth = request_json(urllib.request.Request(
            f"https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token",
            data=form.encode(), headers={"Content-Type": "application/x-www-form-urlencoded"},
        ))
        self.base = f"{STORE}/submission/v1/product/{product}"
        self.headers = {"Authorization": "Bearer " + auth["access_token"], "X-Seller-Account-Id": seller}

    def call(self, method: str, path: str, patch: dict | None = None) -> dict:
        request = urllib.request.Request(self.base + path, method=method, headers=self.headers)
        if patch is not None:
            request.data = json.dumps(patch).encode()
            request.add_header("Content-Type", "application/json")
        result = request_json(request)
        errors = [e for e in result.get("errors") or [] if e.get("code", "").lower() != "warning"]
        if result.get("isSuccess") is not True or errors:
            raise RuntimeError(f"Store {method} {path} failed. Check the draft and validation errors in Partner Center.")
        data = result.get("responseData") or {}
        if data.get("ongoingSubmissionId") and path != "/submit":
            raise RuntimeError("A Store submission is already in progress. Check Partner Center before retrying.")
        return data


def draft_package(api: Store) -> dict:
    packages = api.call("GET", "/packages")["packages"]
    if len(packages) != 1:
        raise ValueError("Expected exactly one package in the Partner Center draft")
    package = packages[0]
    if package["packageType"].lower() != "exe" or [a.upper() for a in package["architectures"]] != ["X64"]:
        raise ValueError("Expected an x64 EXE package")
    return package


def submit(api: Store, tag: str, patch: dict, digest: str) -> str:
    api.call("GET", "/status")
    package = draft_package(api)
    current = re.fullmatch(
        re.escape(DOWNLOAD) + rf"/v({VERSION})/LokalBot-\1-windows-x86_64-setup\.exe", package["packageUrl"]
    )
    if not current or not re.fullmatch(r"[a-zA-Z0-9_-]+", package["packageId"]):
        raise ValueError("Expected a LokalBot release installer and package ID in the draft")
    if tuple(map(int, current[1].split("."))) >= tuple(map(int, tag[1:].split("."))):
        raise ValueError("The draft already has this or a newer version. Inspect Partner Center before retrying.")
    api.call("PATCH", f"/packages/{package['packageId']}", patch)
    api.call("POST", "/packages/commit")
    deadline = time.monotonic() + 900
    while api.call("GET", "/status").get("isReady") is not True:
        if time.monotonic() >= deadline:
            raise TimeoutError("Package validation timed out. Inspect the draft before retrying.")
        time.sleep(15)
    ready = draft_package(api)
    if (ready["packageUrl"] != patch["packageUrl"] or ready.get("isSilentInstall") is not False
            or ready.get("installerParameters") != SWITCHES):
        raise RuntimeError("Partner Center draft does not match the verified installer")
    if installer(tag) != (patch["packageUrl"], digest):
        raise RuntimeError("Installer changed during package validation")
    submission = api.call("POST", "/submit").get("submissionId")
    if not submission or not re.fullmatch(r"[a-zA-Z0-9_-]+", submission):
        raise RuntimeError("No new submission ID returned. Check Partner Center before retrying.")
    print(f"Submitted for certification. Submission ID {submission}", flush=True)
    for attempt in range(5):
        if attempt:
            time.sleep(30)
        data = api.call("GET", f"/submission/{submission}/status")
        status = data.get("publishingStatus")
        if data.get("hasFailed") or status not in ("INPROGRESS", "PUBLISHED"):
            raise RuntimeError("Store submission failed or status unknown. Check Partner Center.")
        if status == "PUBLISHED":
            return status
    return "INPROGRESS"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--tag", required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--dry-run", action="store_true")
    mode.add_argument("--submit", action="store_true")
    args = parser.parse_args(argv)
    patch, digest = verified_patch(args.tag)
    print(json.dumps({"patch": patch, "digest": digest}, indent=2), flush=True)
    if args.submit:
        print("Store status:", submit(Store(), args.tag, patch, digest))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(f"publish_microsoft_store: {error}")
