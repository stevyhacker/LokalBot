# 0026. Repository size and media storage

- Status: Accepted
- Date: 2026-12-30

## Context

By December 2026, the repository's `.git` object store reached 1.6 GiB (1.17 GiB in `.git/objects/pack` plus loose objects) and the tracked working tree reached 413.2 MiB across 8,602 files (413.7 MiB at commit `021d03e83`). Non-code benchmark dumps and media make up 73.5% (303.8 MiB) of the tracked tree:

| Directory | Tracked size | Tracked files | Primary contents |
| --- | ---: | ---: | --- |
| `Benchmarks/` | 119.7 MiB | 2,106 | Raw `.tar.gz`/`.zip` run archives (75.4 MiB across 30 files), JSON dumps |
| `Assets/` | 83.3 MiB | 65 | README GIFs, demo MP4s, screenshots |
| `Video/` | 57.2 MiB | 418 | `Video/archive/` launch-film draft MP4s (42.6 MiB), active project footage |
| `Website/` | 43.6 MiB | 260 | Static demo MP4s, web assets |

This footprint already creates real operational friction:

- The Claude plugin directory rejects repositories larger than 50 MiB compressed, which forced `.github/workflows/claude-plugin-sync.yml` to mirror `Distribution/claude-plugin/` into a separate repository (`stevyhacker/lokalbot-claude-plugin`).
- Full-history CI checkouts (`fetch-depth: 0` in `.github/workflows/release.yml`, `build.yml`, `ui-tests.yml`, `autocomplete-demo.yml`, and `upgrade-fixtures.yml`) pay the object-store transfer cost on every run.
- Large binary blobs under `Benchmarks/` (including 26.3 MiB and 23.7 MiB `.tar.gz` bundles) and `Video/archive/lokalbot-launch-films/drafts/` (four draft MP4s totaling 42.3 MiB) stay in every clone permanently once committed.

## Future storage boundaries

### New benchmark archives, raw media, and model weights stay out of Git

Commit benchmark reports, small summary tables, scripts, and small deterministic fixtures in `Benchmarks/`. Store large raw run archives (`*.tar.gz`, `*.tgz`, `*.zip`), audio/video captures (`*.mp4`, `*.mov`, `*.wav`), and model weights (`*.gguf`) outside Git: publish shared artifacts on GitHub Releases or Cloudflare R2 and link them from the benchmark Markdown report, or keep working scratch outputs under `Local/` (which Git ignores). `.gitignore` blocks new files matching these extensions under `Benchmarks/` without untracking existing historical files.

Where: `.gitignore`, `Benchmarks/`, `Scripts/tests/test_repo_hygiene.py`.

### Archived video projects keep scripts and manifests only, not rendered drafts

`Video/archive/` stores finished projects for reference; nothing in the repository builds or links to its renders (`Video/archive/README.md`). Active video projects already ignore `.hyperframes/`, `.media/`, `renders/`, `capture/`, and generated audio directories. `.gitignore` extends that boundary to `Video/archive/` so new rendered drafts (`*.mp4`, `*.mov`, `*.wav`), compressed archives (`*.tar.gz`, `*.tgz`, `*.zip`), and weights (`*.gguf`) are never committed there. Keep rendered exports in GitHub Releases, R2, or `Local/`.

Where: `.gitignore`, `Video/archive/`, `Video/archive/README.md`, `Scripts/tests/test_repo_hygiene.py`.

### Plugin mirrors and release bundles keep packaged binaries outside Git

Because this repository exceeds the Claude plugin directory's 50 MiB compressed limit, `.github/workflows/claude-plugin-sync.yml` continues syncing `Distribution/claude-plugin/` to `stevyhacker/lokalbot-claude-plugin`. Built release and MCPB bundles (`dist/LokalBot.mcpb` from `Scripts/release/build-mcpb.sh`, attached by `.github/workflows/mcp-registry.yml`) stay inside git-ignored `dist/` and ship strictly as GitHub Release assets, never checked into source control.

Where: `.github/workflows/claude-plugin-sync.yml`, `.github/workflows/mcp-registry.yml`, `Scripts/release/build-mcpb.sh`, `.gitignore`.

## Historical blob pruning

### Historical blob pruning is a manual offline operation with `git-filter-repo`

Rewriting Git history invalidates commit SHAs, open pull requests, and signed or published release tags referenced by release metadata and package managers. History cleanup is therefore never automated in CI or bundled with feature PRs. When the maintainer decides to shrink `.git` offline, run the following `git-filter-repo` procedure after archiving any removed files worth preserving to GitHub Releases or R2:

1. Take an untouched bare mirror backup first:

```bash
git clone --mirror git@github.com:stevyhacker/LokalBot.git lokalbot-backup.git
```

2. Clone a separate mirror to analyze and prune, and inspect the largest historical paths and blobs:

```bash
git clone --mirror git@github.com:stevyhacker/LokalBot.git lokalbot-prune.git
cd lokalbot-prune.git
git filter-repo --analyze
head -n 40 .git/filter-repo/analysis/path-all-sizes.txt
```

3. Upload any benchmark archives or draft films worth retaining from `Benchmarks/` and `Video/archive/` to GitHub Releases or R2, and update any Markdown links that reference them.

4. Prune archived media and benchmark archive blobs from history:

```bash
git filter-repo \
  --invert-paths \
  --path-glob 'Benchmarks/**/*.tar.gz' \
  --path-glob 'Benchmarks/**/*.tgz' \
  --path-glob 'Benchmarks/**/*.zip' \
  --path-glob 'Video/archive/**/*.mp4' \
  --path-glob 'Video/archive/**/*.mov' \
  --path-glob 'Video/archive/**/*.wav'
```

If `.git/filter-repo/analysis/blob-shas-and-paths.txt` also shows deleted historical blobs (such as earlier rendered videos or packaged binaries) still inflating packs, strip them with explicit `--path` / `--path-glob` rules or `--strip-blobs-bigger-than 10M` only after confirming no required tracked asset in `HEAD` is dropped.

5. Verify the pruned repository in a fresh local clone before pushing anything:

```bash
git count-objects -vH
cd ..
git clone lokalbot-prune.git lokalbot-verify
cd lokalbot-verify
python3 -m unittest discover -s Scripts/tests
python3 Website/generator/render_web.py --check
python3 Scripts/ci/comment-ratchet.py --check
```

6. Coordinate any force-push carefully: rewriting tagged commits changes release tag SHAs (affecting `.github/workflows/release.yml` preflight checks and published package links). Only push `--force --all` (and `--force --tags` if tag rewriting is explicitly intended) once all open branches are merged or rebased, then re-clone local checkouts instead of pulling onto old history.

Where: `.gitignore`, `.github/workflows/release.yml`, `Video/archive/`, `Benchmarks/`.

## Consequences

- Existing tracked files in `Benchmarks/` and `Video/archive/` remain intact until a coordinated offline prune, so existing links, benchmarks, and tests stay green.
- Any newly generated archive, video draft, audio capture, or `.gguf` file under `Benchmarks/` or `Video/archive/` is ignored by Git by default instead of silently growing `.git`.
- `Scripts/tests/test_repo_hygiene.py` verifies the `.gitignore` guards and ADR `Where:` paths on every CI helpers run.
