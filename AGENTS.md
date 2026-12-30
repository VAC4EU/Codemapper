# comap

Rust workspace (`crates/`) with an Angular frontend (`frontend/`).

- `comap-shared`: types shared by the other crates, no DB access
- `comap-codes`: vocabularies and codes
- `comap-app`: mapping model and application logic
- `comap-server`: axum HTTP server
- `comap-cli`: `comap` CLI

DB access should only happen in `comap-codes` and `comap-app` for the respective
DBs

## Commands

- Check: `cargo check`
- Test: `cargo test`
- After changing `sqlx::query!` macros: `make prepare` (updates `.sqlx/`)
- After changing ts-rs types: `make export-ts`

Vocabularies are identified as `NAME/VERSION` (e.g. `ICD10CM/2025_10_01`).
Schema: `crates/*/migrations/`.

## Rules

- Write all prose in Simple Technical English
- Comment only what cannot be derived from identifiers and types
- Never run `comap database migrate`.
- When refactoring, don't keep deprecated wrappers for compatibility; update the callers.
- All assumptions must be checked invariants (in the codes database, per mapping, in the remap, etc)
- Avoid named closures inside functions

## SQL/sqlx

- Prefer `JOIN ... USING` over `JOIN ... ON ... = ...`.
- Use helper views like `vocabularies_series` where applicable.
- Use `sqlx::query_scalar!` when selecting a single column.
