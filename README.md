<div align="center">
  <img src="banner.png" alt="Pace Language Banner" width="100%" />

  <p>
    <a href="https://github.com/pace-lang/pace/actions/workflows/ci.yml"><img src="https://github.com/pace-lang/pace/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="https://github.com/pace-lang/pace/releases"><img src="https://img.shields.io/github/v/release/pace-lang/pace?include_prereleases&label=release" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT" /></a>
  </p>

  _Built for developers. Designed for the AI era. A statically typed, natively compiled language with clean syntax, deterministic ARC, zero-overhead C FFI, and an all-in-one toolchain (`v0.1.0`)._
</div>

---

## Overview

**Pace** (`v0.1.0` public preview) is a compiled, statically typed programming language for native CLIs, network daemons, and C-wrapped services. It pairs clean, readable syntax with deterministic **Automatic Reference Counting (ARC)** (no tracing GC pauses), value `struct`s, `async`/`await` fibers, `actor` concurrency, zero-overhead C FFI, and a single-binary toolchain with machine-readable diagnostics (`--json`).

### Core Design

- **Data vs. Identity (Composition-First):** Value/C-ABI `struct`s, single-thread ARC `class`es, isolated `actor`s with `Sendable` checking, and `trait`/`dyn Trait` composition (no class inheritance).
- **Deterministic ARC, Zero GC Pauses:** Compiles via SSA MIR to C11 (`-O3`) with `mimalloc`, lexical RAII scopes, `weak T?` cycle breaking, and escape analysis stack promotion.
- **Null Safety & Explicit Errors:** No implicit nulls (`T?` with flow narrowing, `?.`, `??`, `!`) and `Result<T, E>` with `?` propagation, inline `catch`, and exhaustive `match`.
- **Zero-Overhead C FFI:** Native `extern fn`, portable `@link(...)` / `@header(...)`, C ABI scalar types (`c_int`, `c_uint`, `c_size`, etc.), `@repr(C)` structs, typed `Ptr<T>` inside `unsafe` blocks, and `pace bindgen`.
- **All-in-One, AI-Friendly Toolchain:** Built-in `std`, package manager, formatter, LSP, test runner (including `--doc`), and structured `--json` outputs (`pace check --json`, `pace doc --json`, `pace build --json`).

> **Status (`v0.1.0` Public Preview):** Verified on Linux, macOS, and Windows with `weak T?` cycle breaking, `Future` ARC, compile-time `Sendable` actor isolation, exact-width C FFI primitives (`i8`–`i64`, `u8`–`u64`, `f32`, `f64`), and a cross-platform evented I/O reactor (`epoll` / `kqueue` / IOCP) tested under ASan/LSan/UBSan/TSan. See [CHANGELOG.md](CHANGELOG.md) for full release notes.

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

- **Collections:** `List<T>`, `Map<K, V>`, `Set<T>`, `Bytes`, and `StringBuilder` with higher-order methods (`map`, `filter`, `reduce`, `flatMap`, `sortBy`, `find`, `any`, `every`).
- **Algebraic Enums & Pattern Matching:** `enum` variants with associated payloads unpacked via exhaustive `match` expressions (with guards and `|` OR patterns).
- **Concurrency:** Lightweight `async`/`await` fibers and isolated `actor`s with message passing.
- **C FFI:** Native C interoperability via `extern fn`, `@link(...)`, `@header(...)`, `@repr(C)`, typed `Ptr<T>` inside `unsafe` blocks, and `pace bindgen`. See [examples/sqlite_app](examples/sqlite_app).

---

## Standard Library (`std`)

Pace includes a batteries-included standard library written in Pace:

- **Core & Collections:** `List`, `Map`, `Set`, `Bytes`, `StringBuilder`
- **System & CLI:** `std.io`, `std.path`, `std.env`, `std.process`, `std.os`, `std.cli`, `std.log`, `std.math`, `std.time`, `std.datetime`
- **Networking & Data:** `std.net`, `std.tls`, `std.http`, `std.ws`, `std.url`, `std.json`, `std.encoding` (`Base64`, `Base64URL`, `Hex`)
- **Testing:** `std.test`

---

## Toolchain & CLI

| Command | Description |
| :--- | :--- |
| `pace new <name>` / `pace init` | Create a new binary or `--lib` package (`pace.toml` & `pace.lock`) |
| `pace run` | Fast cached execution with `.env`/`.env.local` auto-loading and `--watch` |
| `pace build` | Compile native binary (`--release`, `--emit-c`, `--json`, `--watch`) |
| `pace check` | Typecheck workspace (`--json` with machine-applicable fixes, `--watch`) |
| `pace test` | Parallel native test runner (`--doc`, `--name`, `--fail-fast`, `--verbose`, `--watch`) |
| `pace doc` | Generate static HTML, Markdown, or `--json` docs from `///` comments (`--open`) |
| `pace fmt` | Format Pace source files (`--check`, `--stdout`) |
| `pace bindgen` | Generate Pace `extern fn` bindings from C headers |
| `pace add` / `install` / `update` / `publish` | SemVer dependency management (`--locked`, `--frozen`, `--offline`) |
| `pace lsp` | Language Server (completions, hover, go-to-definition, references, symbols, semantic tokens, rename) |

---

## Repository Layout

- `compiler/` — Rust compiler workspace (`pace-lexer`, `pace-parser`, `pace-ast`, `pace-hir`, `pace-ty`, `pace-mir`, `pace-codegen`, `pace-driver`, `pace-lsp`, `pace-pkg`, `pace-cli`, `pace-fmt`, `pace-errors`, `pace-span`)
- `runtime/` — Thin C & `no_std` Rust runtime (`pace_rt`) with ARC, fibers/actors, sockets, TLS, and `mimalloc`
- `std/` — Standard library written in Pace (`std/src`, `std/test`)
- `examples/` — Example applications (`hello_world`, `http_json_client`, `rest_api_server`, `concurrent_actors`, `sqlite_app`, `task_cli`, etc.)
- `test/` — Language, corelib, runtime, and negative compiler test suites
- `benchmarks/` — Multi-language benchmark suite ([BENCHMARK_RESULTS.md](benchmarks/BENCHMARK_RESULTS.md))

---

## Contributing & License

See [.github/CONTRIBUTING.md](.github/CONTRIBUTING.md) for local verification steps and guidelines, and [.github/SECURITY.md](.github/SECURITY.md) for security reporting.  
Pace is licensed under the [MIT License](LICENSE).
