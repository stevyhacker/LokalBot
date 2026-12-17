# Windows code signing (SignPath Foundation)

Part of the [release runbook](../../RELEASING.md) and [Linux and Windows](linux-and-windows.md).

Windows Authenticode signing through [SignPath.io](https://signpath.io) is opt-in. Keep `SIGNPATH_ENABLED` unset until the [SignPath Foundation](https://signpath.org) has completed review, the production certificate is imported, `release-signing` is valid and a test run covers the current package.

## Architecture

1. A separate, secret-free build in `linux-windows-release.yml` (or `build-windows-test` for manual tests) compiles `lokalbot.exe`, `lokalbot-cli.exe` and `lokalbot-inferd.exe` on GitHub-hosted `windows-2025`. All three embed `ProductName = LokalBot`.
2. `windows-sign.yml` submits just those three files in a ZIP under `windows-binaries`. It leaves upstream `vc-runtime/*.dll` untouched, verifies all three Authenticode signatures and repacks the portable ZIP. It then rebuilds the Inno Setup installer from those verified files, submits it under `windows-installer`, verifies its signature and runs the silent install/uninstall check.
3. On a stable tag with signing enabled, `linux-windows-publish` requires signing to succeed. It downloads `release-windows-x86_64-signed` and signs the final ZIP bytes for `windows-x86_64.json` with the separate Ed25519 update key. Prereleases and releases with signing disabled use the original archive and installer. Manual signing tests never publish.

## Check the hosted configuration after packaging changes

Run `uv run --offline python -m unittest Scripts/tests/test_release_signing_boundary.py` from the repository root to check the local rules without submitting a request.

In SignPath, open **LokalBot → Artifact Configurations → Open XML** for each slug. The [GitHub action](https://docs.signpath.io/trusted-build-systems/github) selects the saved configuration by slug. Merging XML in Git does not update SignPath. Compare the rules under `<zip-file>`. If they differ, edit the existing configuration using the linked XML and reopen it to verify the saved rules.

| Hosted slug and source | Required Authenticode rules |
| --- | --- |
| [windows-binaries](../../LinuxWindows/packaging/windows/signpath/windows-binaries.xml) | `lokalbot.exe`, `lokalbot-cli.exe` and `lokalbot-inferd.exe` at the ZIP root, each with `product-name="LokalBot"` and `<authenticode-sign/>`. The original two-file configuration omits the daemon. |
| [windows-installer](../../LinuxWindows/packaging/windows/signpath/windows-installer.xml) | Only `LokalBot-*-windows-x86_64-setup.exe`. Omit `product-name` because Inno Setup 6 space-pads `VersionInfoProductName`. |

## One-time setup (SignPath Foundation onboarding)

1. Create your SignPath account with 2FA. Accept the OSS organization invitation before confirming the CI user email address.
2. Create the SignPath project with slug `lokalbot` bound to repository `stevyhacker/LokalBot`.
3. Link the GitHub.com Trusted Build System to the project and check the SignPath GitHub App has access to the repository.
4. Upload the two XML files above and reopen each saved configuration to verify its rules.
5. Require a trusted build and GitHub origin verification for this repository on both policies.
   - Use the self-signed test certificate for `test-signing`.
   - Bind `release-signing` to the SignPath Foundation production certificate once imported. Require one manual approval by `@stevyhacker` per request. Confirm with SignPath that the configured `refs/tags/v*` matches the connector's tag format. A branch test cannot establish that.
6. Add the GitHub repository secrets.
   ```sh
   gh secret set SIGNPATH_ORG_ID --repo stevyhacker/LokalBot
   gh secret set SIGNPATH_API_TOKEN --repo stevyhacker/LokalBot
   ```
   - Use the SignPath organization UUID for `SIGNPATH_ORG_ID` and the CI user's API token for `SIGNPATH_API_TOKEN`.
7. **Only when authorized to submit two test requests**, run the manual workflow on a reviewed `master` containing the packaging changes. This uses the self-signed certificate and needs no release tag or enablement flag.
   ```sh
   gh workflow run windows-sign.yml --repo stevyhacker/LokalBot --ref master -f signing_policy_slug=test-signing
   ```
   Confirm both requests completed under `test-signing` with the expected repository, workflow, commit and run. Inspect `release-windows-x86_64-signed` as below. Match all four signers to the test certificate. The workflow accepts `UnknownError` with a signer only for self-signed tests. Confirm the silent install/uninstall check passed.
8. Give the SignPath Foundation (`oss-support@signpath.org`) the successful run URL and both request IDs for review.
9. Only after the readiness checks above and separate release-owner authorization, set the repository variable `SIGNPATH_ENABLED` to `true` for future stable tags.

## Approve each production request

Arrange for the approver to be online before tagging. After the macOS release and both archive builds succeed, open the SignPath requests for that run. Check the repository, stable tag, commit, workflow run, `release-signing` policy and file list **each time**. First approve `windows-binaries`. Stay online for `windows-installer`, which appears only after verification and the installer rebuild.

Each request has **30 minutes to complete**, including approval and signing. The **90-minute** signing job leaves 30 minutes in total for transfers, repacking, rebuilding and checks. A denial or timeout blocks both Linux and Windows publication even though the macOS release may already be live. Check for stale pending requests before retrying the failed job. A retry can submit both requests again. Never approve an obsolete attempt or disable signing to bypass a failure.

## Verify the downloaded ZIP and installer

On Windows, put both files in a clean folder, set the version and inspect all four signatures without running the downloads.

```powershell
$version = '1.0.0'
$name = "LokalBot-$version-windows-x86_64"
Expand-Archive -LiteralPath "$name.zip" -DestinationPath .
$files = "$name\lokalbot.exe", "$name\lokalbot-cli.exe", "$name\lokalbot-inferd.exe", "$name-setup.exe"
Get-AuthenticodeSignature -LiteralPath $files -ErrorAction Stop |
  Format-List Path, Status, SignerCertificate, TimeStamperCertificate
```

For production, require four `Valid` signatures, the expected SignPath Foundation certificate and an RFC 3161 timestamp on every file. Compare `(Get-FileHash "$name.zip" -Algorithm SHA256).Hash` with `sha256` in the published `windows-x86_64.json` feed.
