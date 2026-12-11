# task_cli

A real CLI task manager demonstrating:
- `process.args()` subcommand parsing (`list`, `add`, `done`, `clear`, `help`)
- `std:io` file persistence (`File.readText`, `File.writeText`, `File.remove`)
- `enum Status` + `match` formatting
- `class Task` & `class TaskBoard` with `Option<Task>` (`??`) and `Result<T, string>`

```bash
pace run                    # prints sample board if empty, or saved tasks
pace run -- add "Ship v0.1.0" aniket
pace run -- list
pace run -- done 1
pace run -- clear
```
