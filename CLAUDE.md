# iphone-transfer-rust

## Commands

```powershell
cargo test --workspace
cargo clippy --workspace
cargo fmt --check
cargo build --release -p photoxfer-gui -p photoxfer-cli
```

The release build replaces the programs that the shortcuts launch. Close any open PhotoKeep windows first, or the build can't overwrite the .exe files.

## Done

A code change is done when all four commands pass, clippy reports no warnings, and the item's acceptance criteria in `PLAN.md` are met. Test backup behavior on throwaway folders, never on the real library or archive.

## Gotchas

- Never delete `target\release` or run a plain `cargo clean` in the main checkout (`C:\TestCode\iphone-transfer-rust`). The PhotoKeep shortcut (and the older PhotoXfer Desktop one) and the backup script launch the .exe files there. To free space in the `wt-codex-*` worktrees, run `cargo clean --profile dev`.
