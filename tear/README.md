# Tear tests for OpenCopper

Model tests (stateful sequences against the real `Store`) and property tests
(version parsing) using [tear](https://github.com/anomalyco/tear).

This crate is a standalone workspace (`[workspace]` in `Cargo.toml`), so the
app's `Cargo.lock` and CI build are untouched.

## Setup (once per machine)

```sh
cargo install --locked --git https://github.com/anomalyco/tear tear-cli
# on Windows, run inside a VS developer shell (cl.exe on PATH), e.g.:
#   pwsh -File ../target/install-tear.ps1   (helper used during setup)
```

## Run

```sh
# model tests (tear builds and serves this crate's binary)
tear test tear/Cargo.toml --runs 300

# property tests (plain cargo test)
cargo test --manifest-path tear/Cargo.toml
```

Failures shrink to a minimal case and print a `tpbt1_…` replay token:

```sh
tear test tear/Cargo.toml --test store --replay tpbt1_…
```
