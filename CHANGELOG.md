# Changelog

All notable changes to the **Pace** programming language and toolchain are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

### Performance
- **Lazy Collection Backing Buffers & Zero-Copy Socket Reads (`pace-rt`, `pace-ty`, `pace-mir`):** Deferred `mi_malloc`/`mi_calloc` in empty `pace_list_new`, `pace_map_new`, `pace_set_new`, and `pace_bytes_new` until first insert (`data/entries = NULL, capacity = 0`), added `StringBuilder.withCapacity(cap)` (`pace_sb_with_capacity`), and eliminated temporary heap allocation + `memcpy` in `pace_net_recv` / `pace_net_recv_bytes` using an 8 KB stack buffer (or direct read into `PaceBytes` for larger reads).
- **Exact-Deadline Reactor Sleep & `O(1)` `EPOLLET` Epoll Indexing (`pace-rt` `concurrency.c`, `net.c`):** Removed the `10 ms` idle wakeup cap in `pace_await_fiber` so timers and I/O sleep until the exact next deadline, indexed `IoWaitEntry` waiters in an `fd`-keyed hash table (`FdWaitSlot`) with a separate deadline list, and switched Linux `epoll` registration from per-op `EPOLLONESHOT` + `EPOLL_CTL_MOD` to persistent `EPOLLET` registration (with `pace_reactor_forget_fd` on `pace_net_close`).
- **Wake Fibers on `pace_net_close`, Async DNS & `accept4` (`pace-rt` `concurrency.c`, `net.c`, `std.http`):** Updated `pace_reactor_forget_fd` to wake all `pace_fiber_wait_io` readers/writers with `-1` on close (and set `EBADF`/`WSAENOTSOCK` in `pace_net_wait_ready`) so `HttpServerConfig.acceptPollMs` defaults to `-1` and `HttpServer.serve()` blocks cleanly without `100 ms` polling, switched Linux `pace_net_tcp_accept` to `accept4(..., SOCK_NONBLOCK | SOCK_CLOEXEC)`, and offloaded blocking `getaddrinfo()` in `pace_net_tcp_connect` / `pace_net_resolve` to a worker thread via `pace_fiber_run_blocking`.

### Fixed
- **TLS Handshake Timeout in `UnbufferedClientConnection` (`pace-rt` `tls.rs`):** Transitioned `ConnectionState::TransmitTlsData` to continue driving `process_tls_records` after `tx.done()` instead of blocking on `read_more_tls` once the client `Finished` flight is sent, and drained remaining buffered records in `Action::NeedRead` when `discard > 0 && incoming_used < incoming.len()`.
- **Tree-Shaking `trait_impls` Pruning (`pace-mir`):** Pruned `MirProgram.trait_impls` entries whose implementation functions were eliminated by `TreeShaker`, preventing `c_backend` from emitting `pace_dyn_tramp_*` wrappers that call removed functions.
- **`dyn Trait` Dispatch for Builtin Extensions (`pace-mir`, `pace-codegen`):** Collected `extension ... on <Type> with <Trait>` implementations into `MirProgram.trait_impls` and emitted vtables, trampolines, and ARC-safe data boxing in `emit_dyn_trait_runtime` and `Rvalue::MakeDynTrait` for non-`Struct`/`Class`/`Enum`/`Actor` types (such as `string`, `int`, `float`, `Bytes`, and collections).
- **`PaceResult` Container Boxing Leak & Empty Map/Set Lazy Init (`pace-codegen`, `pace-rt`):** Added `pace_result_box_alloc` and `pace_result_deinit_*` helpers in `pace_runtime.h` and used them in `emit_box_for_collection`/`emit_box_for_ptr` so `Result<T, E>` values boxed in `List`/`Map`/`Future`/`Result` retain and release RC `.value`/`.error` payloads instead of leaking or dangling; also passed `0` capacity from `Rvalue::MapNew` and `Rvalue::SetNew` so empty `{}`/`Set()` literals defer buffer allocation.
- **FFI `Ptr` Return Cast (`pace-codegen`):** Emitted explicit `(void*)` / `(T*)` casts on `extern fn` calls returning `Ptr` / `Ptr<T>` so `@header(...)` C functions returning `const void *` (such as `sqlite3_column_blob`) compile without `-Wdiscarded-qualifiers` warnings.
- **Unused-Symbol / Unused-Import False Positives (`pace-ty`):** Suppressed `[W001]` unused-function warnings on `export`ed symbols in non-entry library modules when running/building scripts, and marked imports referenced in `with Trait` clauses and uninstantiated generic declarations/bounds as used.
- **Duplicate-Method Diagnostic (`pace-ty`):** Report `"Duplicate method '...'"` when a class defines the same method twice instead of misleadingly reporting `"Method '...' shadows a parent method. Use '@override' annotation"`.
- **Zero-Size Virtual Files (`pace-rt` `stdlib.c`):** Updated `pace_read_all_stream()` to fall through to the streaming read loop when `fseek`/`ftell` reports `sz == 0`, enabling `File.readText("/proc/self/status")` and similar virtual/proc files.
- **Actor-Worker Fiber Deadlock & Data Race (`pace-rt`, `pace-ty`):** Synchronized `pace_spawn_fiber()` and `pace_sleep()` calls from actor worker threads (`in_actor_worker`) through a `sched_mutex`/`sched_cs`-protected pending fiber queue drained on the main event loop thread (avoiding unsynchronized access to `ready_queue_head/tail`, `sleep_queue`, and `fiber_ctx_pool`), updated `fiber_trampoline`/`fiber_sleep_trampoline`/`win_fiber_trampoline` to signal `platform_notify_done(&fiber->is_done)`, made `PaceFiber.awaited` atomic, and enforced `Sendable` isolation on `async` calls made from actor context in `pace-ty`.

## [0.2.0] - 2026-12-17

### Added
- **Dart-Style Extension Blocks (`pace-ast`, `pace-parser`, `pace-fmt`, `pace-hir`, `pace-ty`, `pace-mir`, `pace-driver`, `pace-lsp`, `examples`):** Added `[export] extension [Name] on <Type> [with <Trait>]` blocks supporting import-scoped static dispatch on built-in, own, imported, and generic types (`List<T>`), `with Trait` conformances with orphan-rule enforcement, `async fn` and optional chaining (`opt?.method()`), `ExtName(x).method()` disambiguation, `static fn` methods, `pace doc` extraction, and `pace-lsp` completion/hover/goto/symbols (showcased in `examples/language_tour/src/extensions.pace`).
- **`IntoBytes` Trait & Extensions (`std.io`):** Added `IntoBytes` along with `BytesIntoBytes` (`Bytes`) and `StringIntoBytes` (`string`) extensions in `std.io`.
- **CLI & Test Runner Polish (`pace-cli`, `pace-driver`):** Added `pace test --json`, `--locked`/`--frozen`/`--offline` flags on `pace check`, parallelized `pace test --doc` with binary caching and ```` ```pace,ignore ```` tag support, and improved `pace build --json` / `pace check --json` stdout hygiene.
- **LSP Negative-Test Directive Support (`pace-lsp`):** Suppressed diagnostics matching `// expect-error:` and `// expect-warning:` comments in `pace-lsp`.
- **LSP Navigation & Docs (`pace-lsp`):** Added import-path `goto` on `import` declarations, `textDocument/typeDefinition`, `textDocument/implementation` (jumping from traits to implementing classes/structs/actors), and `///` doc comments in `completion` and `signatureHelp`.
- **Multi-Span Secondary Labels (`pace-errors`, `pace-ty`, `pace-lsp`):** Added `SecondaryLabel` support to `Diagnostic` (rendered with secondary labels in `ariadne`, `"labels"` in `--json` output, and `related_information` in LSP), including declaration-site labels on `ImmutableAssignment` (`E003`).
- **Compile-Time Package Metadata (`pace-ty`, `pace-mir`, `pace-driver`):** Added `packageVersion()` and `PACE_PKG_VERSION` compile-time builtins resolved from the enclosing `pace.toml` `[package].version` (falling back to the `PACE_PKG_VERSION` environment variable).
- **HTTP Router & WebSocket Loopback Test Coverage (`std.http`, `std.ws`):** Added tests in `std/test/http_ws_test.pace` covering `HttpRouter.any()`, `HttpRouter.staticDir()` (file serving, `index.html`, `404`, and path-traversal rejection), `408`/`413`/`431` `Response` statuses, and re-enabled full `std.ws` loopback (`send`, `sendBinary`, `recv`, and `ping`/`pong`).
- **FFI & `unsafe` Ergonomics (`pace-ast`, `pace-parser`, `pace-fmt`, `pace-hir`, `pace-ty`, `pace-mir`, `pace-codegen`, `pace-driver`, `pace-cli`):** Added `extern { ... }` / `extern "C" { ... }` blocks with inherited `@link`/`@header`/`@cfg` and `private` visibility, `@cname("...")` C symbol aliasing on `extern fn` / `extern const`, `sizeOf<T>()` and `alignOf<T>()` compile-time/codegen intrinsics, `@cfg(os = "...")` conditional compilation (`linux`, `macos`/`darwin`, `windows`), macOS `@link(framework: "...")` linking, stack out-pointer ergonomics (uninitialized `var out: T` with `.addr()` and implicit `Ptr<T>` -> `Ptr` conversion), `unused_unsafe` warnings for unnecessary or nested `unsafe` blocks, and `pace bindgen` polish (grouped `extern "C" { ... }` blocks, `framework:` links, and `@cname` for Pace-keyword collisions).
- **Test Framework & Runner Upgrades (`std.test`, `pace test`, `pace-rt`):** Added `TestSummary`, `testSummary()`, `passedCount()`, `failedCount()`, `skippedCount()`, `todo()`, `assertLe()`, `assertGe()`, `assertInRange()`, `assertStartsWith()`, `assertEndsWith()`, `assertNotContains()`, `assertListContains()`, `assertMapHasKey()`, `assertBytesEq()`, streaming `JoinSet` output with per-file summaries in `pace test`, and automatic `atexit` test finalization.
- **Cryptography Primitives (`std.crypto`, `pace-rt`):** Added `std.crypto` (`sha256()`, `sha256Hex()`, `sha256Text()`, `hmacSha256()`, `hmacSha256Hex()`, `hmacSha256Verify()`, `pbkdf2Sha256()`, `constantTimeEq()`, `constantTimeEqStr()`, and `randomBytes()`) backed by `ring` in `pace-rt`.
- **TOML Parser & Encoder (`std.toml`):** Added `std.toml` (`TomlValue`, `TomlKind`, `toml.parse()`, `toml.read()`, `toml.encode()`, `toml.write()`) supporting tables, dotted/quoted keys, `[[array_of_tables]]`, inline tables, multiline basic/literal strings, hex/oct/bin/underscored integers, floats, booleans, and `getPath()`/`setPath()` editing.
- **JSON File & Bytes Helpers (`std.json`):** Added `json.read()`, `json.readObject()`, `json.decodeFile()`, `json.decodeBytes()`, `json.write()`, and `json.writePretty()`.
- **TLS `Bytes` & `TCP_NODELAY` (`std.tls`, `pace-rt`):** Added `TlsStream.sendBytes()`, `sendAllBytes()`, `recvBytes()`, and `setNoDelay()` backed by native `pace_tls_send_bytes`, `pace_tls_recv_bytes`, and `pace_tls_set_nodelay` builtins (with `TCP_NODELAY` enabled by default on `TlsStream.connect`).
- **WebSocket Improvements (`std.ws`):** Added `WebSocket.sendBytes(Bytes)`, `WsMessage.bytes()`, `WsMessage.closeCode()` / `closeReason()`, `WsMessage.isContinuation()`, configurable `maxFrameBytes`, `TCP_NODELAY` on `ws://` connections, and OS CSPRNG (`os.randomBytes`) for `Sec-WebSocket-Key` and frame masking.
- **Streaming HTTP & Router Hooks (`std.http`):** Added `StreamWriter` (`write()`, `writeBytes()`, `writeSse()`), `Response.stream(...)` / `Response.sse(...)` with `Transfer-Encoding: chunked` server support, `HttpRouter.onNotFound(...)` / `onMethodNotAllowed(...)`, `CorsConfig` / `corsMiddleware()` / `HttpRouter.cors()`, `Request.bearerToken()`, and `HttpServerConfig.noDelay` (default `true`, `.withNoDelay()`).
- **Stdlib Utilities (`std.time`, `std.process`, `std.encoding`):** Added `time.monotonicNs()` / `time.elapsedNs(startNs)` (nanosecond monotonic clock), `process.which(cmd)`, and `encoding.escapeHtml(s)`.
- **UUID & OS CSPRNG (`std.uuid`, `std.os.randomBytes`):** Added `pace_os_random_bytes` in `pace-rt` (backed by `ring`'s OS CSPRNG), `os.randomBytes(len)`, and `std.uuid.Uuid` (`v4()`, `v7()`, `nil()`, `max()`, `parse()`, `fromBytes()`, `toString()`, `toBytes()`, `version()`, `isNil()`, `equals()`).
- **Auto `git init` on Project Creation (`pace new`, `pace init`):** Automatically initializes a Git repository (`git init -q`) when creating or initializing a project if `.git` does not already exist.
- **Stdlib Net, Process & UUID Test Suite (`std.net`, `std.process`, `std.uuid`):** Added `std/test/net_process_uuid_test.pace` covering `resolve`, loopback `TcpListener`/`TcpStream`/`UdpSocket`, `process.run`/`runArgs`/`exec`/`which`/`cwd`, and `Uuid` generation/parsing/validation.
- **HTTP Loopback & Helper Test Coverage (`std.http`):** Expanded `std/test/http_ws_test.pace` with `async` loopback tests for `HttpServer`, `HttpClient` keep-alive, empty `POST`, `Transfer-Encoding: chunked` streaming, `HttpRouter.mount` + middleware, `fetch()`, plus `Cookie`/`Response`/`Request` helper assertions.
- **Core & Data Format Test Coverage (`std.test`, `std.url`, `std.encoding`, `std.datetime`, `std.time`, `std.io`, `std.json`):** Added `todoCount()` in `std.test` and expanded `core_test.pace`, `pure_std_test.pace`, `json_test.pace`, and `test_framework_test.pace` covering IPv6 `Url` round-trips, `hex`/`base64`/`base64Url` offsets, `DateTime` ISO parsing/arithmetic, `Stopwatch`, `Duration.div(0)`, `Directory`/`File`/`FileHandle`, `JsonValue` depth limits, and `assertNull`/`assertNotNull`.

### Performance
- **Inlined `StringBuilder` Append Fast Path (`pace-rt`):** Inlined `pace_sb_append` and `pace_sb_append_cstr_len` in `pace_runtime.h` while keeping reallocation out-of-line (`pace_sb_ensure_slow`), cutting `String Concat (N=10K)` from `2.091 ms` to `1.603 ms` (`0.046 ms` in-process).
- **Cached TLS `ClientConfig` & Cursor-Based Read Buffer (`pace-rt`):** Cached the default `rustls::ClientConfig` (`RootCertStore` + `webpki_roots`) once across connections and replaced `Vec::drain` on `PaceTlsConn.decrypted` with a `decrypted_used` cursor.
- **HTTP Headers, Route Matching & Write Coalescing (`std.http`):** Replaced `HttpHeaders` linear list scans with `Map`-backed lookup/insertion order, pre-split route segments at registration (`_matchRouteSegments`), and coalesced headers + small response bodies ($\le 16\,\text{KB}$) into a single socket write.
- **Deterministic Module Ordering & Shared `tu_objs` Cache:** Changed `Program.modules` from `HashMap` to `BTreeMap` so `DefId`/C-type generation is deterministic across runs, and shared `pace build` TU object caches under `pace_cache_root()/build/tu_objs` — cutting warm `std.json` release compile times from `~1.2 s` to `192 ms` (~6.3× faster).
- **Stack-Buffered String Interpolation & Fast Integer Formatting:** Replaced heap-allocated `PaceStringBuilder` + `snprintf` in string interpolation/`print` and `pace_int_to_string` with a 256-byte stack-buffered `PaceStringBuilder` (`pace_sb_init_stack`/`pace_sb_finish_stack`) and a direct `pace_format_i64` formatter, cutting `Object Churn Cache` (`200K Ops`) from `58.56 ms` to `41.10 ms` (~30% faster).
- **Bounded-Chunk Socket Writes (`std.net`, `std.tls`):** Extracted shared `sendAllString` / `sendAllBytes` helpers in `_internal.pace` using 64 KB bounded slices to eliminate O(n²) tail-slicing on partial writes in `TcpStream` and `TlsStream`.
- **Linear HTTP & WebSocket Buffering (`std.http`, `std.ws`):** Replaced O(n²) chunked-body concatenation and multipart boundary slicing in `_readHttpMessage` / `_parseMultipartBody` with `StringBuilder` and `indexOfFrom`, and added a `_readPos` cursor to `WebSocket._readExact` to avoid slicing `readBuf` on every frame read.
- **Core Stdlib Allocations & Loops (`std.url`, `std.encoding`, `std.path`, `std.io`):** Rewrote `url.formatQuery` with `StringBuilder`, made `encoding.escapeHtml` single-pass with lazy `StringBuilder` allocation, replaced O(n²) trailing-slash trimming in `path.dirname`/`basename` with `_trimTrailingSlashes`, and switched `FileHandle.readAllBytes` to `Bytes.append`.

### Removed
- **Removed `finishTests()` Boilerplate (`std.test`):** `std.test` now auto-finalizes via `atexit` (`pace_test_register_finish` / `pace_test_mark_failed`), so test files no longer need `finishTests()` at the end of `main()`.

### Performance
- **Lazy Collection Backing Buffers & Zero-Copy Socket Reads (`pace-rt`, `pace-ty`, `pace-mir`):** Deferred `mi_malloc`/`mi_calloc` in empty `pace_list_new`, `pace_map_new`, `pace_set_new`, and `pace_bytes_new` until first insert (`data/entries = NULL, capacity = 0`), added `StringBuilder.withCapacity(cap)` (`pace_sb_with_capacity`), and eliminated temporary heap allocation + `memcpy` in `pace_net_recv` / `pace_net_recv_bytes` using an 8 KB stack buffer (or direct read into `PaceBytes` for larger reads).
- **Exact-Deadline Reactor Sleep & `O(1)` `EPOLLET` Epoll Indexing (`pace-rt` `concurrency.c`, `net.c`):** Removed the `10 ms` idle wakeup cap in `pace_await_fiber` so timers and I/O sleep until the exact next deadline, indexed `IoWaitEntry` waiters in an `fd`-keyed hash table (`FdWaitSlot`) with a separate deadline list, and switched Linux `epoll` registration from per-op `EPOLLONESHOT` + `EPOLL_CTL_MOD` to persistent `EPOLLET` registration (with `pace_reactor_forget_fd` on `pace_net_close`).
- **Wake Fibers on `pace_net_close`, Async DNS & `accept4` (`pace-rt` `concurrency.c`, `net.c`, `std.http`):** Updated `pace_reactor_forget_fd` to wake all `pace_fiber_wait_io` readers/writers with `-1` on close (and set `EBADF`/`WSAENOTSOCK` in `pace_net_wait_ready`) so `HttpServerConfig.acceptPollMs` defaults to `-1` and `HttpServer.serve()` blocks cleanly without `100 ms` polling, switched Linux `pace_net_tcp_accept` to `accept4(..., SOCK_NONBLOCK | SOCK_CLOEXEC)`, and offloaded blocking `getaddrinfo()` in `pace_net_tcp_connect` / `pace_net_resolve` to a worker thread via `pace_fiber_run_blocking`.

### Fixed
- **Windows MSVC Runtime Compatibility (`pace-rt`):** Guarded `__builtin_expect` via `PACE_UNLIKELY` in `pace_runtime.h` to fix `LNK2019` unresolved external symbol errors when building `pace_rt.lib` with MSVC `cl.exe`.
- **Parallel `pace test` Cache Race (`pace-driver`):** Pruned cache entries after executing the compiled binary, protected the active binary from eviction, and cleaned up orphaned `.deps` files.
- **MIR `extra_releases` CFG Reachability (`pace-mir`):** Guarded return-site `extra_releases` with forward CFG reachability so `Release` is not emitted on return paths where a local was never assigned.
- **Statement-Temporary ARC Release (`pace-mir`):** Wrapped `ExprStmt` in a statement temporary scope and released unmoved coerced temporaries in boxed `Stmt::Var` initializers so overwritten fields, collections, and captured variables run `deinit()` immediately instead of waiting until block exit.
- **`std.path` & `std.test` Audit:** Fixed Windows drive-letter `isAbsolute` / `normalize` root-clamping (`C:/..` -> `C:/`) and added `///` doc comments across `std.path` and `std.test` public APIs.
- **Formatter Optional Closure Types (`pace fmt`):** Preserved parentheses around `((A) -> B)?` optional closure types in `pace-fmt` instead of stripping them into `(A) -> B?`.
- **Stdlib Hardening (`std.encoding`, `std.io`, `std.net`, `std.datetime`):** Fixed `encoding.escapeHtml` UTF-8 byte-vs-char slicing (`sliceBytes`), made `FileHandle.readAll()` accumulate via `FileHandle.readAllBytes()` to avoid splitting multi-byte UTF-8 across chunks, added optional `backlog` to `TcpListener.bind()`, and added `DateTime.equals()`.
- **TLS `close_notify` Hang Prevention (`pace-rt`):** Bounded `pace_tls_close` `close_notify` write with a `250 ms` deadline instead of the `10 s` fallback timeout.
- **WebSocket RFC 6455 Compliance (`std.ws`):** Added fragmented message reassembly (`FIN == 0` / continuation frames), masking direction enforcement, 64-bit payload length MSB validation, and byte-accurate URL slicing (`sliceBytes`).
- **`HEAD` `Content-Length` & Request-Line Validation (`std.http`):** Included `Content-Length` on `HEAD` responses while omitting the body, and tightened HTTP request-line validation.
- **Strict Project SDK Constraint Enforcement (`pace-pkg`):** Replaced the advisory `warn_if_stricter_sdk` warning with `ensure_dep_sdk_compatible` in `pace add` and dependency resolution so packages requiring a newer Pace SDK than the project's `[environment].sdk` are filtered out or rejected with an explicit error instead of silently added.
- **Formatter Blank-Line Preservation & Block Spacing (`pace fmt`):** Added `format_module_with_source` to preserve intentional blank lines, group consecutive top-level `let`/`var`/`const` declarations, and insert clean blank lines around multi-line block statements and section comments.
- **UUID Validation & UTF-8 Brace Stripping (`std.uuid`):** Validated 16-byte length with defensive copy in `Uuid.init` and switched `{...}` stripping in `Uuid.parse` to `sliceBytes`.
- **HTTP & WebSocket Hardening (`std.http`, `std.ws`):** Returned explicit errors on unexpected EOF or invalid chunk sizes in `_readHttpMessage`, sent `Content-Length: 0` on empty `POST`/`PUT`/`PATCH`, skipped pooled retries on non-idempotent `POST`/`PATCH`, added `HttpClient.deinit()`, stripped `Host` on cross-origin redirects while preserving `HEAD` on `303`, fixed duplicate `Connection` headers, ran `router.middlewares` before WebSocket upgrades, used `File.size()` for `HEAD` in `staticDir`, and validated custom WS headers/control frames while ignoring unsolicited `Pong` frames mid-fragmentation.
- **Core & Data Format Hardening (`std.url`, `std.json`, `std.encoding`, `std.time`, `std.log`, `std.test`):** Re-encoded `path`/`fragment` and re-bracketed IPv6 hosts in `Url.toString()`, propagated `JsonValue` depth-limit errors through `_appendJsonTo()` and `json.tryEncode()`, fixed `_base64DecodeWith` error offsets for `v1`/`v3`, guarded `Duration.div(0)`, suppressed `Logger.log(LEVEL_SILENT, ...)`, and filtered `skip` after `--pace-test-name` in `testing/runner.pace`.

### Changed
- **Unified Brace Imports & Explicit `export` Visibility (Breaking Change) (`pace-ast`, `pace-parser`, `pace-fmt`, `pace-hir`, `pace-ty`, `pace-pkg`, `pace-lsp`, `std`, `examples`):**
  - Replaced `import mod show A, B` / `import mod hide C` with unified brace imports: `import mod { A, B as C }` (with per-symbol `as` aliasing and multi-line formatting in `pace fmt`) and `import mod { * }` for explicit wildcards.
  - Switched top-level module declarations (`fn`, `class`, `struct`, `enum`, `trait`, `type`, `let`, `var`, `const`, `extern`) to **file-private by default**, requiring `export` to expose symbols across modules/packages (replacing top-level `private`, while keeping `private` for `class`/`struct`/`actor` members).
  - Updated `pace new --lib` template, `std/`, `examples/`, `test/`, and `pace-lsp` to use `export` and `{ ... }` imports.
- **Demand-Driven FFI & Extern Tree Shaking (`pace-mir`):** Upgraded `TreeShaker` to prune uncalled `MirExternFunction`s, unreferenced `MirExternConst`s, and their associated C struct/enum definitions before C codegen.
- **Compiler Hygiene:** Moved `pace-lexer` to `[dev-dependencies]` in `pace-ty/Cargo.toml` (0 `cargo build` and `cargo clippy --workspace --all-targets` warnings).
- **Persistent Bounded Caching:** Moved compiler runtime, `pace run`, `pace test`, and ephemeral build/test temp directories from `/tmp` to `dirs::cache_dir()/pace` (`PACE_CACHE_DIR` override), added bounded LRU pruning (`256` entries / `512 MB`) for `run` and `test` binary caches, and wired `pace clean --cache` to clean the compiler cache as well.
- **Compiler Hygiene:** Removed `unused_dependencies` warnings in `pace-hir` and `pace-ty`.

---

## [0.1.0] - 2026-12-14

Initial public preview release of the **Pace** programming language, compiler, runtime, standard library, package manager, and editor tooling.

### Language
- **Type & Memory Safety:** Static type checking with type inference, strict `T?` null safety (`?.`, `??`, `!`), and `Result<T, E>` error handling (`?`, `catch`).
- **Types & Polymorphism:** Value `struct`s, reference `class`es, `trait`s and `dyn Trait` dynamic dispatch, tagged `enum`s with exhaustive `match`, monomorphized generics, and closures.
- **Concurrency & Resource Management:** `actor`s with compile-time `Sendable` isolation, `async`/`await` fibers, and lexical `defer` / RAII scopes.

### Compiler & Runtime
- **Native Compilation:** C11 (`-O3`) backend with `mimalloc`, deterministic Automatic Reference Counting (ARC), `weak T?` cycle breaking, Escape Analysis stack promotion, and MIR optimization passes.
- **Evented Runtime:** Cross-platform non-blocking I/O reactor (`epoll` on Linux, `kqueue` on macOS, IOCP on Windows).

### C FFI & `unsafe`
- **Native Interop:** Zero-overhead `extern fn`, `@link`, and `@header` C bindings with exact-width and C ABI scalar types (`i8`–`i64`, `u8`–`u64`, `f32`, `f64`, `c_int`, `c_uint`, `c_size`, etc.).
- **Safety Guarantees:** `@repr(C)` struct layout enforcement, typed `Ptr<T>` operations inside `unsafe` blocks, and `pace bindgen` for generating bindings from C headers.

### Standard Library (`std`)
- **Collections:** `List<T>`, `Map<K, V>`, `Set<T>`, `Bytes`, `StringBuilder`.
- **System & CLI:** `io`, `path`, `env`, `process`, `os`, `cli`, `log`, `math`, `time`, `datetime`.
- **Networking & Data:** `net`, `tls`, `http`, `ws`, `url`, `json`, `encoding` (`Base64`, `Base64URL`, `Hex`).
- **Testing:** Built-in `std.test` assertion and test runner module.

### Toolchain, Package Manager & Editor Support
- **All-in-One CLI (`pace`):** `new`, `init`, `run`, `build`, `check` (with `--json` machine-readable diagnostics), `test` (including `--doc`), `doc`, `fmt`, `bindgen`, and `lsp`.
- **Package Management:** `pace.toml` / `pace.lock` workflow with `add`, `install`, `update`, and `publish`.
- **IDE Support:** Built-in Language Server (`pace lsp`) and official VS Code extension with syntax highlighting, snippets, and formatting.
