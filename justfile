# Workspace tasks. `just --list` describes each recipe; `just check` runs every
# check: formatting, clippy, the tests, cargo-deny and the WebAssembly build of
# pmd-web, all on the Rust that rust-toolchain.toml pins.

[private]
default:
    @just --list

# Format all Rust sources in place
fmt:
    cargo fmt --all

# Check Rust formatting without changing files
fmt-check:
    cargo fmt --all --check

# Run clippy on all targets with warnings denied
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# Run every test in the workspace, and the examples in the documentation, which nextest leaves out
test:
    cargo nextest run --workspace --locked
    cargo test --doc --workspace --locked

# Check the dependencies' advisories, licences, bans and sources with cargo-deny (deny.toml)
deny:
    cargo deny check

# Build pmd-web as a WebAssembly module, target/wasm32-unknown-unknown/release/pmd_web.wasm
wasm:
    cargo build -p pmd-web --target wasm32-unknown-unknown --release --locked

# Run fmt-check, lint, test, deny and wasm, stopping at the first failure
check: fmt-check lint test deny wasm

# Package and build each crate that is published, as crates.io would get it, without publishing
package:
    cargo package --workspace --exclude pmd-web --locked

# Publish the crates to crates.io, each after those it depends on (RELEASING.md)
publish-crates:
    cargo publish --workspace --exclude pmd-web --locked
