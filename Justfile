# Workspace developer gates for the argy workspace.

test:
    cargo test --workspace --all-features

check:
    typos
    cargo semver-checks check-release --workspace
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings -W clippy::pedantic -W clippy::nursery

# Sweep stale Cargo target artifacts while keeping artifacts resolved by build/test.
gc-target:
    cargo mark-sweep --cmd "build --workspace" --cmd "test --no-run --workspace"

# Preview the same sweep without deleting anything.
gc-target-dry:
    cargo mark-sweep --dry-run --cmd "build --workspace" --cmd "test --no-run --workspace"
