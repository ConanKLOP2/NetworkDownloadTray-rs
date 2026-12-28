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

## D3: One-shot working-set trim after hide-to-tray and after a minimized start

- **Date:** 2026-12-24.
- **Decision:** `window::trim_working_set()` calls `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)` once in `hide_to_tray()` right after `destroy()` (user action only: X, Esc, minimize-to-tray button), and once in `main()` just before the message loop when the window is not opened at start. Never from the 1 s tick, `show()`, `exit_app()` or a timer. No `HeapCompact` (frees tens of KB only).
- **Why:** destroying the window frees heap but the touched comctl32/uxtheme/dwmapi/GDI pages stay in the working set (about 11 MB working set vs about 2 MB private bytes in the README measurements).
- **Measured (2026-12-28, one machine, release builds, master vs this change):** tray start, working set at 8 s: 11.5–12.2 MB before, 1.1–1.2 MB after (3 runs each; 1.1–2.4 MB at 43 s). Hide after showing the window: 15.6 MB before, 1.5 MB at 5 s and 3.1 MB at 65 s after (one clean pair). Private bytes unchanged (about 2–3 MB). Process CPU over 60 s: 47–78 ms before, 16–63 ms after (timer-resolution noise). comctl32 is no longer loaded before the window is first shown; its own share of the saving was not isolated.
- **Not measured:** repeated open/hide cycles, long runs, soft page fault counts.
- **Reverse:** delete `trim_working_set` and its two calls.
