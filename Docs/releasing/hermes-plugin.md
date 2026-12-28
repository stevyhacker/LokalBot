# Maintaining LokalBot for Hermes

The [package](../../Distribution/hermes-plugin/README.md) uses the Python SDK bundled with Hermes. The plugin and desktop app have separate release cycles. Pin a commit that will remain available after merge. If a squash changes the SHA, refresh `HERMES_PIN` in `Website/generator/guide_pages.py` and regenerate the site.

## Verify a candidate

Run in the Hermes environment, with a disposable profile and only synthetic meetings. The plugin CI matrix checks two pinned Hermes releases on Linux and the newer SDK with native macOS and Windows helpers. Record the actual OS, Hermes version, SDK API version, Python version, native CLI version and isolation mode for each additional check.

```sh
hermes plugins manifest ./Distribution/hermes-plugin --check
hermes plugins validate ./Distribution/hermes-plugin --require-sdk --install-deps
python -m unittest discover -s Scripts/tests -p test_hermes_plugin.py -v
```

When declarations change, run the manifest command without `--check`, inspect the change and bump the plugin version. In a disposable CI environment, set `HERMES_TEST_CLI` to the absolute path of a verified native executable. Linux tests discover the binary in a temporary home. On macOS and Windows the test supplies the extracted helper path and a temporary storage root so the helper keeps its bundled dependencies. Production calls never forward this override. Keep real libraries out of tests.

1. For each of `plugins.isolation: host` and `plugins.isolation: in_process`, start with a fresh profile and install from the exact candidate pin. Check CLI, TUI and Desktop separately. Verify that a second viewer, messaging and scheduled calls are refused. Test native Windows separately from WSL.
2. Run the demo without the app. Install the app and try a live search before and after granting meeting access. In the English Orders API sample, expect the reversal around 01:59–02:38. Backfill remains open around 02:54–03:26. Check the actual returned timestamps. Repeat in a second sample language.
3. Remove the sample. Check an empty result, then test a different synthetic meeting with a personal commitment. Revoke access and retry in the same chat. Disable and remove the plugin. Check that other settings and library content remain intact.
4. Verify the guide download and copy buttons at narrow and wide widths. Distinguish model answer quality from tool correctness. Record untested combinations.

## Prepare local review files

Use a checkout of the intended public commit and the Hermes environment (ruamel.yaml or PyYAML). Pass only platforms that passed the checks. This Linux example writes a JSON-form YAML document and a draft review body under ignored `Local/hermes/`. It performs no upload, submission or remote pin verification.

```sh
python Scripts/release/prepare-hermes-catalog.py "$(git rev-parse HEAD)" --tested-platform linux
python "$HERMES_SOURCE/scripts/validate_plugin_catalog.py" Local/hermes/plugin-catalog/lokalbot.yaml
```

Review the [admission rules](https://github.com/NousResearch/hermes-agent/blob/main/plugin-catalog/README.md), inspect any scanner warnings and confirm the guide resolves. Keep the upstream change to one YAML file. Each update needs a new pin and review of the range since the previous one. Only switch the public instructions to installation by name after catalog lookup and a fresh installation succeed. For rollback, disable the plugin and return to the previous reviewed pin.

## Thirty-second demo

| Time | Show | Say |
| --- | --- | --- |
| 0–6s | Synthetic Orders API meeting at 00:56 | “We planned to remove ETA. Would you ship that change?” |
| 6–16s | Ask Hermes about ETA and open its cited moment at 01:59 in LokalBot | “Maya changed the decision a minute later. ETA stays exactly as it is.” |
| 16–24s | Compare the 02:15 confirmation with a tiny example response | “Keep v2. Leave ETA alone. Omit the delivery window when unknown.” |
| 24–30s | Show the setup prompt | “Try the synthetic call before sharing a meeting.” |

Release caption — “The first answer would have broken the API. [Find the decision that stuck with Hermes and LokalBot](https://www.lokalbot.com/hermes).”

## Voluntary pilot worksheet

For a first cohort of 10 new LokalBot users from Hermes, try for 7 correct, cited live answers within 24 hours and 4 repeat users within a week. These are hypotheses. Record the week and placement, use aggregate numbers only and keep existing users separate. Never collect prompts, identifiers, recordings, screenshots or private content.

| Measure | Count / eligible total | How to interpret |
| --- | --- | --- |
| Visits by catalog, readme, setup and demo link | — | Only use existing aggregate reporting. Low reach suggests revisiting the example and title. |
| Download clicks / same-source guide visits | — | An intent signal only. Improve the platform instructions if weak. |
| First correct live answer / new setup starts | — | Voluntary confirmation within 24 hours. Exclude previews. Record broad time ranges and blockers such as model download, CLI discovery or permissions. |
| Repeated on a different day / activated users with seven days elapsed | — | Record nonresponses separately. If weak, test the weekly commitments prompt. |

Fixed UTM labels collect nothing on their own. Mark missing data unknown. Never infer installation from visits or downloads. Add no tracking code. If activation misses the target, tackle the most common setup failure before expanding the tool set.
