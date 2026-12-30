# Workspace Demo

Minimal virtual monorepo showing `[workspace]`, `members = ["packages/*"]`,
`[workspace.dependencies]`, and `{ workspace = true }` inheritance.

```bash
pace check --workspace
pace test --workspace
pace build --workspace
pace run -p ws_app
```
