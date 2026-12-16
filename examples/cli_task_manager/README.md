# cli_task_manager

CLI task manager with JSON file persistence and summary reporting using `std.io`, `std.json`, and `std.process`.

## Run

Run the built-in demo:

```bash
pace run src/main.pace
```

Or pass CLI commands:

```bash
pace run src/main.pace -- list
pace run src/main.pace -- add "Ship v0.2.0"
pace run src/main.pace -- done 1
```

## Test

```bash
pace test
```
