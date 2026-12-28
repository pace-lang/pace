# Pace Language Cheat-Sheet

Concise offline reference for the installed Pace SDK.

## Bindings & Types
- `let x = 1` (immutable), `var y = 2` (mutable), `const MAX = 100` (compile-time constant)
- Primitives: `int`, `float`, `bool`, `string`, `Unit`
- Collections: `List<T>`, `Map<K, V>` (no `Vec`, `HashMap`, or `Set` keywords)
- Optionals: `T?`, `null`, optional chaining `a?.b`, null-coalescing `a ?? b`, `if let x = opt { ... }`
- Errors: `Result<T, E>`, `ok(val)`, `error(err)`, propagate with `?` (no `try`/`catch`/`throw`)

## Visibility & Imports
- Declarations are **public by default**; use `private` to restrict visibility (no `pub` keyword)
- Standard library: `import std.json`, `import std.path`, `import std.http`
- Dependencies: `import pkg` or `import pkg.submodule` (no relative `./` imports)

## Data & Behavior (Composition, Not Inheritance)
- `struct Point { x: float, y: float }` — value type with auto-generated constructor `Point(1.0, 2.0)`
- `enum Role { guest, admin(level: int) }` — algebraic enum; exhaustive `match`
- `trait Serializable { fn toJson() -> string }` — capability (no `interface` keyword)
- `class User with Serializable { ... }` — ARC reference type, constructor `fn init(...)` or `init(...)`, `static fn ...` (no `extends`/`super`/`@override`)
- `actor Counter { ... }` — isolated concurrent message-passing entity

## Functions & Closures
- `fn add(a: int, b: int) -> int { return a + b }`
- Closures capture strongly by default; break cycles with `[weak self]`
- Async functions use `async fn` and `await`

## Explicit Non-Goals
- No borrow checker, `move`/`own` keywords, or lifetime annotations
- No `pub`, `interface`, `extends`, `super`, `try`/`catch`/`throw`, `Vec`, or `HashMap`

## Workflow Commands
- `pace doc std` — list available `std.*` modules
- `pace doc std.<module>` — compact public signatures for a std module
- `pace doc <pkg>` / `pace doc <pkg.module>` — compact public signatures for a dependency
- `pace doc --search <term>` — search public symbols across `std` and installed deps
- `pace check --json` — typecheck with structured diagnostics
- `pace test --json` — run tests with structured results
