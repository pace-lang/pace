<div align="center">
  <img src="banner.png" alt="Pace Language Banner" width="100%" />

_Built for developers. Designed for the AI era. A statically typed, natively compiled language with Dart-clean syntax, deterministic ARC, effortless C FFI, and an all-in-one toolchain (`v0.1.0` pre-public)._

</div>

---

## Overview

**Pace** (`v0.1.0` pre-public) is a compiled, statically typed programming language for native CLIs, network daemons, and C-wrapped services. It pairs Dart-clean, readable syntax with deterministic **Automatic Reference Counting (ARC)** (no tracing GC pauses), value `struct`s, `async`/`await` fibers, `actor` concurrency, zero-overhead C FFI, and a Bun-style single-binary toolchain with machine-readable diagnostics (`--json`).

### Core Design

- **Data vs. Identity (Composition-First)**: Value/C-ABI `struct`s, single-thread ARC `class`es, isolated `actor`s, and `trait`/`dyn Trait` composition (no class inheritance).
- **Deterministic ARC, Zero GC Pauses**: Compiles via SSA MIR to native C with `mimalloc`, lexical RAII scopes, and escape analysis.
- **Null Safety & Explicit Errors**: No implicit nulls (`T?` with flow narrowing, `?.`, `??`, `!`) and `Result<T, E>` with `?` propagation, inline `catch`, and exhaustive `match`.
- **Effortless C FFI**: Bind native C libraries directly with `extern fn`, portable `@link(...)`, and `Ptr`.
- **All-in-One, AI-Friendly Toolchain**: Built-in `std`, package manager, formatter, LSP, test runner, and structured `--json` outputs (`pace check --json`, `pace doc --json`, `pace build --json`).

> **Pre-Public Status (`v0.1.0`)**: Pace is in active pre-public development with `weak T?` cycle breaking, `Future` ARC, compile-time `Sendable` actor isolation, exact-width C FFI primitives (`i8..i64`, `u8..u64`, `f32`, `f64`), and the cross-platform evented I/O reactor (`epoll`/`kqueue`/IOCP) verified under ASan/LSan/UBSan/TSan.

---

## Installation

**Linux / macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/pace-lang/pace/main/installer/install.ps1 | iex
```

**Docker**

```bash
docker pull ghcr.io/pace-lang/pace:0.1
```

**Build from Source**

```bash
git clone https://github.com/pace-lang/pace.git
cd pace/compiler
cargo build --release --bin pace
```

---

## Quick Start

```bash
pace new hello_pace
cd hello_pace
pace run
```

---

## Language Tour

```pace
trait Serializable {
    fn toJson() -> string
}

class User with Serializable {
    let name: string
    let email: string?

    fn init(name: string, email: string?) {
        self.name = name
        self.email = email
    }

    fn toJson() -> string {
        let contact = self.email ?? "none"
        return "{\"name\":\"${self.name}\",\"email\":\"${contact}\"}"
    }
}

fn fetchUser(id: int) -> Result<User, string> {
    if id < 0 {
        return error("Invalid ID: ${id}")
    }
    return ok(User(name: "Alice", email: null))
}

fn main() {
    let user = fetchUser(1) catch err {
        println("Error: ${err}")
        return
    }
    println(user.toJson())
}
```

### Key Capabilities

- **Collections**: `List<T>`, `Map<K, V>`, `Set<T>`, and `StringBuilder` with higher-order methods (`map`, `filter`, `reduce`, `flatMap`, `sortBy`, `find`, `any`, `every`).
- **Algebraic Enums & Pattern Matching**: `enum` variants with associated payloads unpacked via exhaustive `match` expressions (with guards and `|` OR patterns).
- **Concurrency**: Lightweight `async`/`await` fibers and isolated `actor`s with message passing.
- **C FFI**: Native C interoperability via `extern fn`, portable `@link(...)` (`-l<name>`, `-L<dir>`, `pkg-config:<pkg>`, `-framework`), and `Ptr` (`Ptr.zero()`, `isNull()`, `readPtr()`, `writePtr()`). See [examples/ffi_sqlite](examples/ffi_sqlite).

---

## Toolchain & CLI

| Command                           | Description                                                                        |
| :-------------------------------- | :--------------------------------------------------------------------------------- |
| `pace new <name>` / `pace init`   | Create a new binary or `--lib` package (`pace.toml` & `pace.lock`)                 |
| `pace run`                        | Fast cached execution with `.env`/`.env.local` auto-loading and `--watch`          |
| `pace build`                      | Compile native binary (`--release`, `--emit-c`, `--json`, `--watch`)               |
| `pace check`                      | Typecheck workspace (`--json`, `--watch`)                                          |
| `pace test`                       | Parallel native test runner (`--doc`, `--name`, `--fail-fast`, `--verbose`, `--watch`) |
| `pace doc`                        | Generate static HTML, Markdown, or `--json` docs from `///` comments (`--open`)    |
| `pace fmt`                        | Format Pace source files (`--check`, `--stdout`)                                   |
| `pace add` / `install` / `update` | SemVer dependency management (`--locked`, `--frozen`, `--offline`)                 |
| `pace lsp`                        | Language Server (completions, hover, references, symbols, semantic tokens, rename) |

---

## Repository Layout

- `compiler/` — Rust compiler workspace (`pace-lexer`, `pace-parser`, `pace-ast`, `pace-hir`, `pace-ty`, `pace-mir`, `pace-codegen`, `pace-driver`, `pace-lsp`, `pace-pkg`, `pace-cli`, `pace-fmt`, `pace-errors`, `pace-span`)
- `runtime/` — Thin C & `no_std` Rust runtime (`pace_rt`) with ARC, fibers/actors, sockets, TLS, and `mimalloc`
- `std/` — Standard library written in Pace (`std/src`, `std/test`)
- `examples/` — Example applications (`hello_world`, `http_json_client`, `rest_api_server`, `concurrent_actors`, `ffi_sqlite`, `task_cli`, etc.)
- `test/` — Language, corelib, runtime, and negative compiler test suites
- `benchmarks/` — Multi-language benchmark suite (Pace vs Rust, Zig, Go, Dart, Java, Python)

---

## Contributing & License

See [.github/CONTRIBUTING.md](.github/CONTRIBUTING.md) for local verification steps and guidelines, and [.github/SECURITY.md](.github/SECURITY.md) for security reporting.  
Pace is licensed under the [MIT License](LICENSE).
