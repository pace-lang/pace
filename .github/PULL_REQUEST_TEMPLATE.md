## Summary

<!-- Briefly describe what this PR changes and why. -->

## Type of Change

- [ ] Bug fix
- [ ] New feature / language or stdlib improvement
- [ ] Tooling / CLI / LSP
- [ ] Documentation / examples
- [ ] CI / build / refactor

## Checklist

- [ ] `cargo check --workspace` & `cargo clippy --workspace --all-targets` pass (in `compiler/`)
- [ ] `cargo test --manifest-path compiler/Cargo.toml --workspace` passes
- [ ] `cargo test --manifest-path runtime/Cargo.toml` passes
- [ ] `pace test` and `(cd std && ../compiler/target/debug/pace test)` pass
- [ ] `pace fmt --check examples test/corelib test/language test/runtime std/src std/test` passes
- [ ] Added or updated tests covering the change
