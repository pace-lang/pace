# Pace Standard Library (`std`)

Version: `0.1.0`

The standard library package (`pace_std`) for the [Pace](https://github.com/Pace-Lang/pace) programming language.

## Modules

- `std.io` — File, directory, and streaming `FileHandle` I/O (`readAll`, `writeLine`, `readLine`, `File`, `Directory`)
- `std.math` — Mathematical constants (`PI`, `E`, `TAU`, `INF`, `NAN`), trig, rounding, `lerp`, `gcd`/`lcm`, and `randomInt`
- `std.os` — OS platform and system info (`os.name`, `os.arch`, `os.cpus`, `os.tempDir`, `os.eol`)
- `std.env` — Environment variables (`get`, `getOr`, `getInt`, `getBool`, `require`, `set`, `remove`) and `.env` loader (`loadDotEnv`)
- `std.process` — Process execution (`run`, `runArgs`, `exec`, `ProcessOutput`) and exit helpers
- `std.time` — Clocks, sleep, `Duration`, and `Stopwatch`
- `std.datetime` — ISO-8601 `DateTime` parsing, formatting, comparisons, and calendar arithmetic
- `std.json` — JSON AST (`JsonValue`), parser, and encoder (`JsonSerializable`)
- `std.net` — TCP/UDP networking (`TcpStream`, `TcpListener`, `UdpSocket`) and DNS resolution
- `std.tls` — TLS client sockets (`TlsStream`)
- `std.ws` — RFC 6455 WebSocket client and server upgrade helpers
- `std.http` — Config-first HTTP/1.1 client (`fetch`, `HttpClient`, `HttpClientConfig`), `HttpRouter` (`405`/`HEAD` fallback, `StaticDirConfig`, `CorsConfig` / `corsMiddleware`), `Request` (`bearerToken`, `json`, `form`, `multipart`), `Response`, and `HttpServer` (`HttpServerConfig`)
- `std.path` — Cross-platform path joining (`path.join`), normalization, and inspection
- `std.url` — URL parsing (`Url.parse` with IPv6 support), formatting, and query string encoding/decoding
- `std.cli` — Command-line flag, option, and positional argument parsing
- `std.log` — Level-filtered structured logger (`setLevel`, `debug`, `info`, `warn`, `error`, `Logger`)
- `std.test` — Test runner and assertion primitives (`assertEq`, `assertOk`, `assertLen`, `assertApproxEq`, etc.)

## Running Standard Library Tests

```bash
cd std
pace check
pace test
```
