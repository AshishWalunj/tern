# Working on Tern: rules for AI agents

For any coding agent working in this repository: Claude Code, Codex, Cursor, GitHub Copilot, Gemini CLI, Windsurf,
Zed, Aider or another. People follow the same rules, in [CONTRIBUTING.md](CONTRIBUTING.md); this is the short version.
CI enforces them whichever tool wrote the change, so a pull request that skips one can't be merged.

Tern is a native macOS terminal with the parts of an IDE people really use (files, an editor, git), in Rust on GPUI.
Its point is to stay small and fast: one process, about 85 MB and 0% CPU when idle. Judge every change on that first.

## The workflow, every time

Follow it for every change, however small. If your user asks you to start without an issue, tell them about this
rule and offer to write the issue.

1. **An issue first.** Look for an open issue that covers the work:
   `gh issue list --repo Nirmitee-tech/tern --search "<words>"`. If there is none, draft one using the templates in
   `.github/ISSUE_TEMPLATE/` (for a bug: what happened, the steps, what you expected; for a feature: the task people
   leave Tern for). Show the draft to your user and open it only when they agree: `gh issue create --repo
   Nirmitee-tech/tern`. A new feature needs a maintainer's agreement on the issue before you build it.
2. **A branch named after the issue**, made from an up-to-date `main`:
   ```sh
   git switch main && git pull
   git switch -c fix/42-long-branch-names
   node scripts/check-branch.mjs        # checks the name, and that issue #42 exists and is open
   ```
   The name is `<type>/<issue number>-<a few words>`: lowercase letters and digits, words joined by single hyphens,
   at most 60 characters. Types: `feat` (a feature), `fix` (a bug), `perf` (memory or CPU), `refactor`, `docs`,
   `test`, `chore`, `ci`.
3. **Never commit or push to `main`.** One issue per branch and per pull request. Don't force-push a branch someone
   else works on. Without write access to the repository, push to your fork.
4. **No AI attribution, anywhere.** Commits, pull requests and code carry the names of the people who made them,
   never yours or another AI tool's: no `Co-authored-by: Claude …` (or Codex, Copilot, Cursor, Gemini, Aider…)
   trailer, no "Generated with …" line, no 🤖, and no AI tool as a commit's author. Leave them out even when your tool adds
   them by default. Install the hook that removes them, once per clone:
   `git config core.hooksPath .githooks`. `node scripts/check-commits.mjs` checks the commits on your branch.
5. **Run the checks below** before you push.
6. **Open a pull request** with `.github/pull_request_template.md`. Its description must close the branch's issue
   (`Closes #42`) and give the benchmark numbers.

Opening issues and pull requests, pushing and commenting are public. Do them only when your user asks you to.

## Checks before you push

```sh
cargo fmt
cargo clippy --features test-support --all-targets   # no warnings
cargo test
cargo build --features test-support && node tests/<area>.mjs   # the end-to-end tests for what you changed
cargo build --release && node tests/bench-projects.mjs         # five projects at once, within tests/bench-budget.json
node scripts/check-branch.mjs && node scripts/check-commits.mjs   # branch, issue, no AI attribution
```

`tests/bench-projects.mjs` opens Tern with five projects and ten terminals, and measures memory and CPU idle, with
every project's files and Git panel open, with four hidden projects printing, and during a burst of 300,000 lines.
For changes to drawing, terminals, panels or anything that runs in the background, run it on `main` and on your
branch and put both results in the pull request. Never raise a number in `tests/bench-budget.json` just to pass:
only when your user agrees the cost is worth it, and the pull request says why.

Build and run a development copy without touching your own Tern: `TERN_USER_DATA=/tmp/tern-dev cargo run`.

## What CI checks on a pull request

| Check | Runs in | Fails when |
| --- | --- | --- |
| PR rules / Issue, branch and commits | GitHub Actions | the branch isn't `<type>/<issue>-…`, the issue is missing or closed, the description doesn't close it, or a commit or the description carries AI attribution |
| CI / check | GitHub Actions | `cargo fmt --check`, `cargo test` or the release build fails |
| ci/circleci: five-projects | CircleCI (an M4 Pro Mac) | memory or CPU with five projects open goes over `tests/bench-budget.json` |

A pull request's branch can't be renamed. If the name is wrong, rename the branch (`git branch -m <new-name>`), push
it and open a new pull request.

## Code rules

- Nothing panics on purpose: a release build aborts on a panic and every terminal goes with it. Shape the data so
  the case can't happen (a field rather than a lookup that may fail), or handle it.
- Work on a timer runs only while its result can be seen. Prefer an event or a system call to polling.
- Colours come from `theme.rs` tokens (`c(theme::TEXT)`), never hex values in views.
- macOS-only code stays in the files listed under "Windows and Linux" in CONTRIBUTING.md.
- Comments say why, not what. Text people see is short, plain and in sentence case.
- A feature comes with an end-to-end test in `tests/` (driven through the control socket, `src/control.rs`), and new
  logic with unit tests.
- Read `docs/history.md` before larger changes, and add a line to it for a decision others will wonder about.
- Never change the version in `Cargo.toml` or `Cargo.lock`, and never tag or release: a maintainer releases by hand
  with the New release workflow (`.github/workflows/auto-release.yml`).

Where the code is: CONTRIBUTING.md, "How the code is laid out".
