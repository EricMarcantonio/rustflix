## What and why

<!-- Link the issue: Fixes #123. Explain the user-visible change, not the file list. -->

## How it was verified

```
# paste the exact commands and their result lines
cargo fmt --all -- --check
CARGO_BUILD_JOBS=2 cargo clippy -p <crate> --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 cargo test --workspace
```

## Reviewer must check manually

<!-- behaviour that tests cannot cover, platform limitations, anything you could not run -->

## Scope and risk

- [ ] No unrelated files changed
- [ ] Public API change listed below (or "none")
- [ ] Security/privacy reviewed (secrets, paths, URLs, downloaded files)
- [ ] Docs updated (`docs/production/` when behaviour/platform support changed)
- [ ] Commits signed

Public API changes:

Known limitations:
