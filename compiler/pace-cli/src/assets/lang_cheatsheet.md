# Pace Language Cheat-Sheet

Concise offline reference for the installed Pace SDK.

## Bindings & Types
- `let x = 1` (immutable), `var y = 2` (mutable), `const MAX = 100` (compile-time constant)
- Primitives: `int`, `float`, `bool`, `string`, `Unit`
- Collections: `List<T>`, `Map<K, V>`
- Optionals: `T?`, `null`, optional chaining `a?.b`, null-coalescing `a ?? b`, `if let x = opt { ... }`
- Errors: `Result<T, E>`, `ok(val)`, `error(err)`, propagate with `?`

## Visibility & Imports
- Declarations are **public by default**; use `private` to restrict visibility
- Standard library: `import std.json`, `import std.path`, `import std.http`
- Dependencies: `import pkg` or `import pkg.submodule`

## Data & Behavior
- `struct Point { x: float, y: float }` — value type with auto-generated constructor `Point(1.0, 2.0)`
- `enum Role { guest, admin(level: int) }` — algebraic enum with exhaustive `match`
- `trait Serializable { fn toJson() -> string }` — capability
- `class User with Serializable { ... }` — ARC reference type with `init(...)` and `static fn ...`
- `actor Counter { ... }` — isolated message-passing entity
- Closures capture strongly by default; break cycles with `[weak self]`
- Async functions use `async fn` and `await`

## Quick Example
```pace
import std.path

struct User {
    name: string
    age: int?
}

fn greet(user: User) -> Result<string, string> {
    if user.name == "" {
        return error("empty name")
    }
    let age = user.age ?? 0
    return ok("${user.name} (${age})")
}

fn main() {
    let u = User("Alice", null)
    match greet(u) {
        ok(msg) => println(msg)
        error(e) => println("error: ${e}")
    }
}
```

## Workflow Commands
- `pace doc std` — list available `std.*` modules
- `pace doc std.<module>` — compact public signatures for a std module
- `pace doc <pkg>` / `pace doc <pkg.module>` — compact public signatures for a dependency
- `pace doc --search <term>` — search public symbols across `std` and installed deps
- `pace check --json` — typecheck with structured diagnostics
- `pace test --json` — run tests with structured results
