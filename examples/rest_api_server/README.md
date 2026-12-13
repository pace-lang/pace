# Pace REST API Server

A native HTTP/1.1 JSON REST & WebSocket server built with `std.http`, `std.json`, `std.time`, and `std.env`.

## Structure

- `src/main.pace` — Server entrypoint (`HttpServerConfig`, `HttpServer.bind`)
- `src/routes.pace` — Route handlers (`/health`, `/test`, `/large-json`, `/api/tasks/*`, `/ws`) and middleware
- `src/store.pace` — In-memory `ApiTask` and `TaskStore`

## Run

```bash
cd examples/rest_api_server
pace run
```

By default it listens on `http://127.0.0.1:8080` (override with `PORT=3000 pace run`).

## Endpoints (Postman / curl)

- `GET http://127.0.0.1:8080/health` — JSON health check
- `GET http://127.0.0.1:8080/test` — Plain-text `test ok` response
- `GET http://127.0.0.1:8080/large-json` — Fetches and returns a 1 MB JSON payload with `X-Fetch-Ms` timing
- `GET http://127.0.0.1:8080/api/tasks` — List tasks
- `GET http://127.0.0.1:8080/api/tasks/1` — Get task by ID
- `POST http://127.0.0.1:8080/api/tasks` with JSON body `{"title": "Test with Postman"}`
- `PATCH http://127.0.0.1:8080/api/tasks/1` — Toggle task `done`
- `DELETE http://127.0.0.1:8080/api/tasks/1` — Delete task
- `WS ws://127.0.0.1:8080/ws` — WebSocket echo & `count` command

## Test

```bash
pace test
```
