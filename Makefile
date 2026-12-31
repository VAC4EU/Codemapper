.PHONY: build
build: comap-server-release dist-frontend

.PHONY: dist-frontend
dist-frontend: export-ts
	$(MAKE) -C frontend dist-codemapper

.PHONY: comap
comap:
	cargo build --bin comap

.PHONY: testing
testing: comap-server-release export-ts
	$(MAKE) -C frontend dist-testing
	cargo run --bin comap-server --release

.PHONY: dev
dev: comap-server export-ts
	$(MAKE) -j2 dev-server dev-frontend

.PHONY: dev-server
dev-server:
	cargo run --bin comap-server

.PHONY: dev-frontend
dev-frontend:
	cd frontend && ng serve --live-reload

.PHONY: comap-server
comap-server:
	cargo build --bin comap-server

.PHONY: news
news:
	pandoc -i NEWS.md -o frontend/src/app/mapping/news-view/news-view.component.html

.PHONY: comap-server-release
comap-server-release:
	cargo build --release --bin comap-server

.PHONY: comap-release
comap-release:
	cargo build --release --bin comap

check:
	cargo check

.PHONY: test
test:
	cargo test --workspace

# Every vocabulary of vocabularies/{umls,non-umls}.csv the database does not have yet or has
# from other inputs. The
# UMLS releases have to be downloaded first: make -C vocabularies/umls download expand.
.PHONY: vocabularies-import
vocabularies-import:
	cargo run --release --bin comap -- import

# The descriptions of vocabularies/non-umls/series.csv; every import writes
# them, too
.PHONY: vocabularies-descriptions
vocabularies-descriptions:
	cargo run --release --bin comap -- vocabularies write-descriptions

TS_BINDINGS = $(abspath frontend/src/app/mapping/generated)

# TypeScript declarations of the mapping data for the frontend
.PHONY: export-ts
export-ts:
	rm -rf $(TS_BINDINGS)
	TS_RS_EXPORT_DIR=$(TS_BINDINGS) cargo test -p comap-server --lib export_bindings

# Offline query data in .sqlx for both databases (`cargo sqlx prepare` takes
# a single DATABASE_URL)
.PHONY: prepare
prepare:
	rm -rf .sqlx && mkdir .sqlx
	touch crates/*/src/lib.rs
	SQLX_OFFLINE=false SQLX_OFFLINE_DIR=$(CURDIR)/.sqlx cargo check --workspace --all-targets

# The examples of remap() in crates/comap-app/tests/fixtures/remap
.PHONY: test-remap
test-remap:
	cargo test -p comap-app --lib fixtures

# Rewrite the outcomes of the remap examples from the current remap()
.PHONY: update-remap
update-remap:
	UPDATE_FIXTURES=1 cargo test -p comap-app --lib fixtures

.PHONY: db-dump db-dump-app db-dump-codes
db-dump: db-dump-app db-dump-codes

db-dump-app db-dump-codes: db-dump-%:
	pg_dump comap-$* | gzip > comap-$*.sql.gz


FRONTEND_DIST = frontend/dist-codemapper/browser
FRONTEND_ROOT = /var/www/comap

# On the server: make build && sudo make install
.PHONY: install
install:
	test -x target/release/comap-server
	test -f $(FRONTEND_DIST)/index.html
	install -d -m 755 $(FRONTEND_ROOT)
	rsync -r --delete --chmod=D755,F644 $(FRONTEND_DIST)/ $(FRONTEND_ROOT)/
	id -u comap >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin comap
	install -m 755 target/release/comap-server /usr/local/bin/comap-server
	install -m 644 deploy/comap-server.service /etc/systemd/system/comap-server.service
	systemctl daemon-reload
	systemctl try-restart comap-server
