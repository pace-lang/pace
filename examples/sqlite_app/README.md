# `sqlite_app`

A file-backed SQLite3 task-tracker example powered by the `sqlite` registry package (`sqlite = "^0.1.0"`)—with **zero `extern` or `unsafe` in application code**.

## Structure

- `src/models.pace`: `Task` data model
- `src/task_repo.pace`: `TaskRepository` wrapping `Database` & `Statement`
- `src/main.pace`: CLI entrypoint writing to `tasks.db`
- `test/sqlite_app_test.pace`: File-backed persistence tests

## Run & Test

```bash
pace run
pace test
```
