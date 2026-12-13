Closes #<!-- the issue this branch is named after, e.g. Closes #42 -->

## What and why

<!-- What this changes and the reason for it. -->

## How it was tested

- [ ] `cargo fmt --check`, `cargo clippy --features test-support --all-targets` and `cargo test`
- [ ] The end-to-end tests that cover this area (`node tests/….mjs`), or a new one
- [ ] Tried it by hand in the app (a screenshot helps for visible changes)

## Memory and CPU

<!-- CircleCI runs the five-project benchmark (node tests/bench-projects.mjs) on this pull request and fails it
     over tests/bench-budget.json. For changes to drawing, terminals, panels or background work, also run it on
     main and on this branch on your Mac and paste both. Otherwise write "Not affected". -->
