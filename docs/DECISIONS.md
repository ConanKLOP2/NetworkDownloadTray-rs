# Decision log

Non-obvious decisions: what was decided, why, and how to reverse it. Newest last. Ids are `D<number>` with one heading format; if two branches take the same id, the later one renumbers to the next free id. Rules for keeping this log are in `AGENTS.md`.

## D1: Skip the Windows build for documentation-only changes

- **Date:** 2026-12-04 ([PR 4](https://github.com/ConanKLOP2/NetworkDownloadTray-rs/pull/4)).
- **Decision:** a `changes` job on Ubuntu compares the changed files. The `build` job (fmt, clippy, test, release build on `windows-latest`) is skipped when only `*.md`, `LICENSE`, `.gitignore` or `tools/` changed. It runs whenever anything else changed, and when the comparison fails or has nothing to compare with.
- **Why:** documentation-only PRs spent 76-215 s on the Windows job; the filter job takes about 3 s. The skip is done at job level, so the `build` check still reports "skipped" instead of staying pending, which a workflow-level `paths` filter would cause.
- **Also decided:** newer pushes cancel the older run of a PR, but runs on `master` are grouped by commit and never cancel each other, because each one compares only its own push and a cancelled code change would otherwise go unchecked.
- **Not done:** no dependency cache. The only dependency is `windows-sys`, about 25-30 s of compiling in a 77 s run, against the cost of restoring and saving a cache.
- **Reverse:** make `build` unconditional again (drop the `needs` and `if` lines in `.github/workflows/ci.yml`) and delete the `changes` job.

## D2: Require the `build` check on `master` with a repository ruleset

- **Date:** 2026-12-10.
- **Decision:** ruleset [`master requires build`](https://github.com/ConanKLOP2/NetworkDownloadTray-rs/rules/29171673) on the default branch requires the GitHub Actions check `build`. Branches need not be up to date with `master`, and there are no bypass actors. "Allow auto-merge" was already on.
- **Why:** the user asked for auto-merge. Without a required check GitHub has nothing to wait for and refuses to enable it on a PR. A skipped `build` (see D1) satisfies the rule, so documentation-only PRs still merge.
- **Effect:** a commit without a passing or skipped `build` can no longer be pushed straight to `master`.
- **Reverse:** delete or disable the ruleset under Settings > Rules > Rulesets.
