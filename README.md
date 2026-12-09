<div align="center">
  <img src="banner.png" alt="Pace Language Banner" width="100%" />

_A fast, memory-safe, statically typed language that compiles to native code with deterministic ARC._

</div>

---

## Overview

**Pace** is a compiled, statically typed programming language designed for systems and application development. It pairs modern, readable syntax with native C-backend performance, deterministic **Automatic Reference Counting (ARC)** with **Escape Analysis** (no garbage collector pauses), fiber-based `async`/`await`, isolated `actor` concurrency, zero-overhead C FFI, and an all-in-one developer toolchain.

### Core Design

- **Native Speed, Zero GC Pauses**: Compiles via SSA MIR to native C with `mimalloc`, lexical RAII scopes, escape analysis, and whole-program optimizations.
- **Data vs. Identity**: Clear separation between value/C-ABI `struct`s and reference-counted `class`es (`actor`s for isolated concurrency).
- **Null Safety & Explicit Errors**: No implicit nulls (`T?` with flow narrowing, `?.`, `??`, `!`) and `Result<T, E>` with `?` propagation, inline `catch`, and exhaustive `match`.
- **Batteries-Included**: Built-in `std` (collections, I/O, path, URL, CLI, logging, math, datetime, TCP/UDP, TLS, HTTP/WebSockets, JSON, testing), package manager, formatter, doc generator, and LSP.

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

    @override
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
| `pace test`                       | Parallel native test runner (`--name`, `--fail-fast`, `--verbose`, `--watch`)      |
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
