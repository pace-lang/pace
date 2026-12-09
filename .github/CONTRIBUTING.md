# Contributing to Pace

Thank you for your interest in contributing to Pace!

## Repository Layout

- `compiler/` — Rust workspace (`pace-lexer`, `pace-parser`, `pace-ast`, `pace-hir`, `pace-ty`, `pace-mir`, `pace-codegen`, `pace-driver`, `pace-lsp`, `pace-pkg`, `pace-cli`, `pace-fmt`, `pace-errors`, `pace-span`)
- `runtime/` — C runtime (`pace_rt`) and Rust test harness
- `std/` — Pure Pace standard library (`std/src`, `std/test`)
- `examples/` — Showcase applications
- `test/` — Language, corelib, runtime, and negative compiler tests

## Local Verification

Before opening a pull request, run:

```bash
cd compiler
cargo clippy --workspace --all-targets
cargo test --workspace
cargo build --bin pace
cd ..
cargo test --manifest-path runtime/Cargo.toml
./compiler/target/debug/pace test
(cd std && ../compiler/target/debug/pace check && ../compiler/target/debug/pace test)
./compiler/target/debug/pace fmt --check examples test/corelib test/language test/runtime std/src std/test
```

## Guidelines

- Keep compiler changes minimal and well-tested; prefer implementing new stdlib features in pure `.pace` under `std/src/`.
- Format `.pace` files with `pace fmt` and Rust files with `cargo fmt`.
