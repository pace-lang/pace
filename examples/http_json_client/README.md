# HTTP/JSON Client Example

Demonstrates building a typed HTTP + JSON client in Pace using `std.http`, `std.json`, `std.env`, type aliases, expression-body functions, and `JsonSerializable`.

By default it starts a local loopback JSON API server on an ephemeral port so it runs offline out of the box. You can also set `API_BASE_URL` (including `https://...` URLs) to target an external API.

## Run

```bash
pace check
pace test
pace run
```
