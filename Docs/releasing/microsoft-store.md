# Microsoft Store for Windows

Part of the [release runbook](../../RELEASING.md) and [Linux and Windows](linux-and-windows.md).

The Store downloads the same standalone, per-user Inno Setup 6 EXE as winget.
This keeps the install under `%LOCALAPPDATA%\Programs\LokalBot`, the library
accessible to `lokalbot-cli` and coding agents, and the existing signed ZIP
updater in charge of installed copies. MSIX would require redesigning in-place
updates and reviewing virtualized file access and downloaded executables.
The installer works offline. LokalBot can fetch models, llama-server,
CUDA/Vulkan components and Bun with pi later, separately from installation.
Microsoft [allows app-managed Win32 updates](https://learn.microsoft.com/en-us/legal/windows/agreements/app-developer-agreement)
subject to Store policy. Updating the listing affects new installs.

## First submission in Partner Center

1. Start at [storedeveloper.microsoft.com](https://storedeveloper.microsoft.com/)
   and choose **Get started for free**. Use [Individual](https://learn.microsoft.com/en-us/windows/apps/publish/whats-new-individual-developer)
   for a personal, non-business project. Sign in with a personal Microsoft
   account, complete government ID and selfie verification and confirm the
   publisher profile. For distribution connected with a business, trade or
   profession, select [Company](https://learn.microsoft.com/en-us/windows/apps/publish/whats-new-company-developer)
   and complete legal entity, contact and authority verification. Microsoft
   waives registration fees for both in the new flow. Older entry points can
   still show a fee. Existing publishers can go straight to Partner Center.
2. In [Apps and games](https://aka.ms/submitwindowsapp), select **New product →
   EXE or MSI app**, check availability and reserve **LokalBot**. Start the
   [first submission](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/create-app-submission)
   manually. Keep `MS_STORE_PUBLISH` off until this version is published.
3. Finish [production SignPath setup](windows-signing.md) and release a stable
   version with both approvals. Check the signing and silent install/uninstall
   jobs and [preview the tag](#manual-runs) before using its URL.
   [Microsoft requires](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/app-package-requirements)
   an offline installer and a trusted CA chain to a Microsoft Trusted Root
   Program participant for the installer and every PE file. Verify the shipped
   EXEs and Microsoft runtime DLLs. Check the generated uninstaller during
   certification too. The current external signing pass signs the setup EXE
   and the three LokalBot binaries. It does not separately sign Inno's
   [generated uninstaller](https://jrsoftware.org/ishelp/topic_setup_signeduninstaller.htm).
   Resolve any certification finding before enabling automation.
4. Under [Packages → Add package](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/upload-app-packages)
   create exactly one package. Substitute the same numeric version in both
   positions or copy the preview's `packageUrl`.

   | Field | Value |
   | --- | --- |
   | Package URL | `https://github.com/stevyhacker/LokalBot/releases/download/vX.Y.Z/LokalBot-X.Y.Z-windows-x86_64-setup.exe` |
   | Architecture and app type | **x64**, **EXE** |
   | Languages | Include English (United States), plus other supported languages as appropriate |
   | Silent by default | **No**. Set installer parameters to `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` |
   | Installer handling | Success is `0`. Supply the [Inno Setup exit codes](https://jrsoftware.org/ishelp/topic_setupexitcodes.htm) as the generic error documentation URL |

   Choose **Save draft**, then **Save All**. Wait for upload and validation.
   Confirm Microsoft can fetch the public GitHub URL through its redirect.
   Never paste the expiring CDN destination or a `latest` URL. Leave the release
   and asset available with identical bytes permanently.
5. Set availability, markets, discoverability, free pricing, category and system
   requirements. Complete the age ratings questionnaire. Disclose access to
   personal information, supply the [privacy policy](https://www.lokalbot.com/privacy)
   and [support page](https://www.lokalbot.com/support), and explain local
   recording, optional screen capture, model downloads and agent permissions
   in certification notes. Include steps to try the app with synthetic data.
6. Complete at least one Store listing with a description, square box art and
   one to ten real Windows screenshots (four or more recommended). Use a demo
   library. In **Applicable license terms**, identify GPL-3.0 and link to
   [LICENSE](../../LICENSE) using its public GitHub URL. Provide clear directions
   to the matching source and build scripts at
   `https://github.com/stevyhacker/LokalBot/tree/vX.Y.Z` for each release.
   A persistent listing can link to [all releases](https://github.com/stevyhacker/LokalBot/releases)
   and explain how to find the matching tag. Keep corresponding source freely
   accessible and review the listing terms against GPLv3 section 6 and the
   bundled third-party notices. The workflow does not update listing text.
7. Select **Submit** on the overview, follow certification in Partner Center,
   then check the public listing and a clean Store install on Windows.
   The first submission, URL acceptance and certification require live checks.

## Enable subsequent releases

Follow the [MSI/EXE submission API prerequisites](https://learn.microsoft.com/en-us/windows/apps/publish/store-submission-api#step-1-complete-prerequisites-for-using-the-microsoft-store-submission-api).
Have the directory administrator [associate the Entra tenant](https://learn.microsoft.com/en-us/windows/apps/publish/partner-center/associate-existing-azure-ad-tenant-with-partner-center-account)
with the publisher. Under **Account settings → User management**, add a
dedicated Microsoft Entra application and grant it the **Manager** role.
In the correct tenant, open **App registrations → application → Certificates
& secrets → Client secrets → New client secret**. Store the value immediately
and rotate before expiry. Keep the credentials out of logs, source and shell
history. Set these repository Actions secrets securely.

| GitHub secret | Source |
| --- | --- |
| `MS_STORE_TENANT_ID` | Associated Entra directory (tenant) GUID |
| `MS_STORE_CLIENT_ID` | Registered application's client GUID |
| `MS_STORE_CLIENT_SECRET` | Client secret **value**, distinct from its ID |
| `MS_STORE_SELLER_ID` | Numeric seller ID from Partner Center account identifiers |
| `MS_STORE_PRODUCT_ID` | LokalBot's **Partner Center ID** GUID in Product identity, distinct from the public Store ID and Entra client ID |

Review the entire draft and reserve it for automation. **Submit sends all
pending changes**, including manual listing edits. Set the repository variable
`MS_STORE_PUBLISH=true` only after that review, with `SIGNPATH_ENABLED=true`.
On the next stable tag, [Release](../../.github/workflows/release.yml) waits for
both Windows signing and Linux/Windows publication. The
[Store workflow](../../.github/workflows/microsoft-store.yml) serializes live runs
on GitHub-hosted Windows. Release preparation and prereleases skip it.

## Manual runs

From a reviewed `master`, substitute an existing production-signed release tag.

```sh
gh workflow run microsoft-store.yml --ref master -f tag=vX.Y.Z -f dry_run=true
```

The default preview works before opt-in. It reads GitHub, downloads the EXE,
matches SHA-256, checks Windows Authenticode trust, timestamp, product and file
version, then prints the PATCH and digest without Store secrets or Store API
calls. It cannot validate credentials, draft state or certification. On Windows
with Python and PowerShell 7 the equivalent is
`python -I Scripts/release/publish_microsoft_store.py --tag vX.Y.Z --dry-run`.

To submit a **newer** signed release with both variables enabled, use

```sh
gh workflow run microsoft-store.yml --ref master -f tag=vX.Y.Z -f dry_run=false
```

The [helper](../../Scripts/release/publish_microsoft_store.py) follows the
[Win32 REST contract](https://learn.microsoft.com/en-us/windows/apps/publish/store-submission-api).
It exchanges client credentials at the tenant's `/oauth2/v2.0/token` for scope
`https://api.store.microsoft.com/.default`. Requests under
`https://api.store.microsoft.com/submission/v1/product/{productId}` carry a
bearer token and `X-Seller-Account-Id`.

1. Read `GET /status` and `GET /packages`. Require a single older LokalBot x64 EXE.
2. `PATCH /packages/{packageId}` sets `packageUrl`, `architectures: ["X64"]`,
   `isSilentInstall: false` and `installerParameters`. False means switches are
   required. Languages, EXE type and error handling stay in the existing draft.
   Neither the GitHub digest nor a separate version is sent.
3. `POST /packages/commit`, poll `GET /status` for `isReady` for up to 15 minutes,
   then recheck the draft and GitHub digest before `POST /submit`.
4. Record the returned submission ID and check
   `GET /submission/{submissionId}/status` up to five times, 30 seconds apart.
   **INPROGRESS** means submitted for review. Only **PUBLISHED** confirms
   publication. Check Partner Center until review finishes.

## Recovery and rollback

- A skipped job usually means a missing opt-in, the wrong dispatch branch or a
  prerelease. A signature failure requires a production-signed release. Never
  substitute a SignPath test certificate or replace a stable asset.
- For HTTP 401/403, verify the tenant, application association, Manager role,
  expiry and seller ID. Check the product GUID if the package cannot be found.
- On package errors, inspect upload validation, accessibility of the exact URL,
  silent switches and error documentation. For a timeout, network failure,
  **FAILED** or **UNKNOWN**, inspect the submission and draft before retrying.
  The helper refuses active submissions and equal or older versions. If the
  draft already contains this update, finish it manually or restore the previous
  draft in Partner Center after checking that nothing is in flight.
- Disable `MS_STORE_PUBLISH` to stop future submissions. This leaves pending
  submissions intact. Cancel in Partner Center if still available. For a live
  regression, halt distribution if needed and submit a corrected higher version.
  Handle the [installed app update feed](linux-and-windows.md#rollback)
  separately. Changing GitHub Latest does not revert the Store listing.
