# Pace Standard Library (`std`)

Version: `0.0.0`

The built-in standard library for the [Pace](https://github.com/Pace-Lang/pace) programming language.

## Modules

- `std.io` — File, directory, and streaming `FileHandle` I/O
- `std.math` — Mathematical constants and functions
- `std.os` — OS platform and path helpers
- `std.env` — Environment variables and `.env` loader (`loadDotEnv`)
- `std.process` — Process execution and exit helpers
- `std.time` — Clocks and sleep helpers
- `std.datetime` — Date/time parsing and formatting
- `std.json` — JSON AST (`JsonValue`), parser, and encoder (`JsonSerializable`)
- `std.net` — TCP/UDP networking and DNS resolution
- `std.tls` — TLS client sockets
- `std.ws` — RFC 6455 WebSocket client and server upgrade helpers
- `std.http` — Concurrent HTTP/1.1 client, router, and server
- `std.path` — Cross-platform path joining, normalization, and inspection
- `std.url` — URL parsing, formatting, and query string encoding/decoding
- `std.cli` — Command-line flag, option, and positional argument parsing
- `std.log` — Level-filtered structured logger
- `std.test` — Test runner and assertion primitives

## Running Standard Library Tests

```bash
cd std
pace check
pace test
```
