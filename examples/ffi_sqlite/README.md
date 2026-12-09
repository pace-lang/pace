# SQLite3 C FFI Example (`ffi_sqlite`)

Demonstrates calling a real-world C library (`libsqlite3`) from Pace using:

- `@link("pkg-config:sqlite3")` for portable linking across Linux, macOS, and Windows
- `extern fn` bindings for `sqlite3_*` and libc `calloc`/`free`
- `Ptr` (`Ptr.zero()`, `isNull()`, `readPtr()`) for opaque C handles and out-parameters
- Ergonomic `Database` and `Statement` Pace wrapper classes returning `Result<T, string>`

## Prerequisites

Install the SQLite3 development library (`libsqlite3-dev` on Debian/Ubuntu, `sqlite` via Homebrew on macOS, or `sqlite3.lib` on Windows).

## Run

```bash
pace check
pace test
pace run
```
