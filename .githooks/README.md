# Git hooks for kimai-backend

These hooks run formatters automatically before a commit and stage any changes.

To enable the hooks in this repository, run from the repository root:

```
git config core.hooksPath .githooks
```

After that, commits will run the hooks defined in this folder. The hook will run `cargo fmt --all` for Rust and will also run frontend formatters in `../kimai-aggregator` if `npm` is available.
