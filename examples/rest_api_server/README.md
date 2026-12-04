# Pace REST API Server

A native HTTP/1.1 JSON REST server built with `std.http` and `std.json`.

## Run

```bash
cd examples/rest_api_server
pace run
```

By default it listens on `http://127.0.0.1:8080` (override with `PORT=3000 pace run`).

## Endpoints (Postman / curl)

- `GET http://127.0.0.1:8080/health`
- `GET http://127.0.0.1:8080/tasks`
- `GET http://127.0.0.1:8080/tasks/1`
- `POST http://127.0.0.1:8080/tasks` with JSON body `{"title": "Test with Postman"}`
- `DELETE http://127.0.0.1:8080/tasks/1`

## Test

```bash
pace test
```
