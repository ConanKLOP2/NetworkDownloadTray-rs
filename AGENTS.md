# AGENTS.md

Windows tray app in Rust (`windows-sys`, no runtime). Features and implementation invariants: see `README.md` (Vietnamese).

## Build and test
These are the commands CI runs (`.github/workflows/ci.yml`):
```powershell
cargo fmt --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```
- If rustup has no default toolchain: `$env:RUSTUP_TOOLCHAIN = 'stable'`.
- Never set `RUSTFLAGS` for a release build: it overrides the hardening in `.cargo/config.toml` (`tests/hardening.rs` checks the exe).
- Warnings are errors. A new lint suppression needs a one-line reason.

## Working rules

### Language and files
- Chat answers, PR bodies, README and UI text: Vietnamese. Code, comments, commit messages and these agent files: English.
- `CLAUDE.md` only points here and states the language rule. Keep rules in this file, once, and keep it short.
- Do not commit agent-generated report or status files.
- Update `README.md` in the same PR that changes behaviour.

### Git and PRs
- Never commit on `master`. One branch and one PR per task; no stacked PRs. Parallel agents use separate git worktrees.
- Bring `origin/master` into a branch with a merge. Never rebase published history, force-push, `git reset --hard` shared work, run a bare `git stash`, or skip hooks.
- Never change git identity or repository settings without asking.
- Commit messages: short imperative English subject; use `git commit -F <file>` for several lines; end with the attribution line the session gives. Stage only the task's files.
- PR body is Vietnamese with two sections, **Đã kiểm chứng** (commands run and their results) and **Chưa kiểm chứng** (what was not run or not seen). End it with the attribution line.

### Merging and CI
- The required check is `build` (job `changes` decides whether it runs). Never merge red or pending, never disable or skip a check, and fix a red CI at its cause: no weakened test or lint.
- Merge only when the user has said so for that PR, and only when `build` is green on the exact head: `gh pr merge <N> --merge --match-head-commit <sha>`. Subagents prepare PRs and never merge. If a permission prompt blocks the merge, stop and give the exact command.
- Docs-only changes (`*.md`, `LICENSE`, `.gitignore`, `tools/`) skip the Windows job inside the workflow, so the check still reports. Do not add a workflow-level `paths` filter: it would leave the required check pending.
- A newer push cancels the older run of a PR; runs on `master` are never cancelled.
- After a PR shows MERGED: delete its local and remote branch, remove its worktree and build directory, and update local `master` with `git merge --ff-only origin/master`.
- When a decision is the user's: state the situation, 2-4 options with pros and cons, one recommendation, and what happens next.
- Log each non-obvious decision (what, why, how to reverse) in `docs/DECISIONS.md`, newest last, ids `D<n>`, one heading format, in the PR that makes it. If two branches take the same id, the later one renumbers to the next free id. Record the user's answer there too.

### Tests and safety
- Tests never touch real machine state: the real Run value, `%AppData%` settings or `%LocalAppData%` logs. Use temp dirs and fakes. Some tests write a temporary key under `HKCU\Software\NetworkDownloadTray.Tests` and read the real Run value; they must clean up after themselves.
- Do not send real mouse or keyboard input or capture the user's screen from a test. No fixed-sleep asserts.
- Leave no extra build or scratch directories behind; scratch work lives outside the repo and is removed in the same turn.
- Never commit or print secrets or personal data. Ask before deleting or overwriting user files, installing over a running app, or publishing a release.
- Do not report done on an unverified claim. Rebuild and rerun the commands above on the final head, state a cause only after checking it, and say what was not verified.

### Windows shell
- Default shell is PowerShell 5.1: no `&&`. Do not read-modify-write non-ASCII (Vietnamese) files with `Get-Content`/`Set-Content`; use the Edit/Write tools.
- Git Bash rewrites `/switches` and mangles backslashes: use raw strings for Windows paths.
- Be a good neighbour: other sessions and a runner share the PC. Bound long commands with a timeout, build with `-j 4` or fewer, and stop only processes you started. Stop a running exe before replacing it. After the same failure twice, change the approach.

### Rust
- New `unsafe` blocks get a `// SAFETY:` comment. Existing code has none yet; add them when touching it.
- Use `checked_*`, `try_from` or clamping for sizes and counts that come from the OS or a file, not a bare `+ - *` or `as`.
- Never hold a `&mut` into global state across a call that can re-enter the window procedure (see `README.md`).

## UI review
Each rule says what the tests cover now and what they do not.
1. **Every display mode has a test scene:** dark, light, High Contrast, full and compact layout, diagnostics on and off, no adapter.
   - Covered: full and compact geometry, with and without panels (`layout.rs`).
   - Not covered: the dark drawing (`skin.rs`), High Contrast, diagnostics off.
2. **Check several widths,** including narrow and in-between ones.
   - Covered: `controls_stay_visible_and_apart_at_every_size` sweeps widths 600-2560 and heights 410-1440 at DPI 96/120/144/168/192.
3. **Assert geometry.** A control in the tree is not a control you can see.
   - Covered: the sweep above and `fixed_texts_fit_their_controls` (fixed texts measured in the real fonts, no exceptions).
   - Not covered: column headers, columns inside the visible list at a narrow width, an adapter description, the exe path.
4. **Test data includes the bad cases:** long names and descriptions, Unicode, hundreds of adapters, large numbers, every UI language (English only for now).
   - Covered: large numbers in the text-fit test.
   - Not covered: a window with long names or hundreds of rows.
5. **A UI change is not done until it was rendered and looked at.**
   - No render tool in the repo yet: run the app and look at it on the PC.
6. **The PR states** the scenes, sizes, DPI and modes it did not check.

## Clean up every process a test or script starts

- Whatever a test or script starts (headless browser, dev server, helper) is stopped on every path: pass, fail, timeout, Ctrl+C, and a hard kill of the runner (a detached watcher or a job object).
- Do not trust the spawned PID. Edge and Chrome relaunch themselves and the first process exits at once, so a tree kill of that PID finds nothing. Give each launch a unique `--user-data-dir`, stop every process whose command line holds that name, then delete the profile.
- After a test run, check that nothing it started is left (search command lines for the run's temp prefix) and report leftovers. Stop only processes you started.
