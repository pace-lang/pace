# http_json_service

Native HTTP/JSON REST server, WebSocket, and `HttpClient` example using `std.http` and `std.json`.

## Run

Run the self-contained loopback server + client demo:

```bash
pace run src/main.pace
```

Or start a persistent server on `PORT` (default `8080`):

```bash
pace run src/main.pace -- --serve
```

## Test

```bash
pace test
```
