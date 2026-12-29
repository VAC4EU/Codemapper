
## Components

- `crates/comap-shared`: types that the other crates share, without database access
- `crates/comap-codes`: vocabularies and codes (database `comap-codes`)
- `crates/comap-app`: mapping model and application logic (database `comap-app`)
- `crates/comap-cli`: `comap` CLI
- `crates/comap-server`: HTTP server of the web application
- `frontend/`: frontend of the web application
- `vocabularies/`: configuration of the vocabulary import, UMLS and non-UMLS

`comap` imports the vocabularies, aligns and checks them, and migrates and
remaps the mappings. `comap-server` is the backend of the web application.

## Configuration

`comap` reads the environment and `.env`:

- `COMAP_DATABASE_URL`: the codes database
- `APP_DATABASE_URL`: the app database
- `UTS_API_KEY`: the UMLS download

`comap-server` reads `comap-server.toml`, or the file given as its argument
(`app_database_url`, `codes_database_url`, `bind`, `url`, `api_base_url`, …).

The database schemas are in `crates/*/migrations/`.

## Development

```shell
make dev            # comap-server and ng serve, with live reload
make testing        # release server with the testing build of the frontend
cargo test
make test-remap     # the remap examples in crates/comap-app/tests/fixtures/remap
make update-remap   # rewrite their outcomes from the current remap
```

After a change to:

- a `sqlx::query!` macro: `make prepare` (updates `.sqlx/`, needs both databases)
- a ts-rs type: `make export-ts` (updates `frontend/src/app/mapping/generated`)
- `NEWS.md`: `make news`

`make db-dump` writes `comap-app.sql.gz` and `comap-codes.sql.gz`.

## Migration from CodeMapper

Copy the data of the old `codemapper` database into a new `comap-app`
database, then save each mapping in the latest format, and remap it to the
vocabularies of the codes database:

```shell
createdb comap-app
pushd crates/comap-app; sqlx migrate run; popd

sudo -u postgres pg_dump --disable-triggers --data-only -T cached_descendants'*' -T non_umls'*' -T test1 codemapper| sed 's/^SET transaction_timeout.*//' | gzip > codemapper.sql.gz

psql comap-app -c 'alter table users add column anonymous bool;'
zcat codemapper.sql.gz | psql -v ON_ERROR_STOP=1 -1 comap-app
psql comap-app -c 'alter table users drop column anonymous;'
psql comap-app -c "insert into users (username, password) values ('codemapper', '');"

cargo run --release --bin comap -- mappings migrate-format --user codemapper --output migrate-format.jsonl
cargo run --release --bin comap -- mappings remap --user codemapper --output remap.jsonl
```

Without `--project`, the commands apply to all mappings. With `--dry-run`, they
only report the changes.

## Deployment

```shell
make build && sudo make install
```

Grant the `comap` role access to the databases. Run again after restoring a
dump:

```shell
sudo -u postgres psql -v ON_ERROR_STOP=1 -d comap-app -f deploy/comap-app-grants.sql
sudo -u postgres psql -v ON_ERROR_STOP=1 -d comap-codes -f deploy/comap-codes-grants.sql
```
