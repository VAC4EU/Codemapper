//! Integration tests for the persistency HTTP API.
//!
//! These drive a **running** comap server over HTTP and seed fixtures directly
//! in its app database, so both are read from the environment:
//!
//! - `COMAP_TEST_BASE_URL` — root of the API, e.g. `http://localhost:3000`
//! - `COMAP_TEST_APP_DATABASE_URL` — the same app database the server uses
//!   (falls back to `APP_DATABASE_URL`)
//!
//! When either variable is unset the tests print a notice and pass as a no-op,
//! so `cargo test` stays green without infrastructure. Run them with, e.g.:
//!
//! ```sh
//! COMAP_TEST_BASE_URL=http://localhost:3000 \
//! COMAP_TEST_APP_DATABASE_URL=postgres://localhost/comap-app \
//! cargo test --test persistency -- --test-threads=4
//! ```

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;

use comap_server::sessions::argon2_hash;

const PASSWORD: &str = "test-password-123";
/// Common prefix on every seeded entity so leftovers are easy to spot/purge.
const PREFIX: &str = "comaptest_";

/// Live fixtures for one test: an authenticated HTTP client plus a DB pool for
/// seeding and cleanup. Present only when the environment is configured.
struct Harness {
    db: PgPool,
    client: Client,
    base: String,
    suffix: String,
}

/// Returns `(base_url, app_database_url)` or `None` when the environment is not
/// configured, in which case the caller should skip.
fn config() -> Option<(String, String)> {
    let base = std::env::var("COMAP_TEST_BASE_URL").ok()?;
    let db = std::env::var("COMAP_TEST_APP_DATABASE_URL")
        .or_else(|_| std::env::var("APP_DATABASE_URL"))
        .ok()?;
    Some((base, db))
}

/// Process-wide unique token, keeping parallel tests from colliding on names.
fn empty_mapping() -> Value {
    serde_json::json!({
        "meta": {
            "allowedTags": [],
            "ignoreTermTypes": [],
            "ignoreSemanticTypes": [],
            "includeDescendants": false,
        },
        "vocabularies": {},
        "concepts": {},
        "codes": {},
        "unassigned": {},
    })
}

fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{t}_{n}")
}

impl Harness {
    /// Connect, seed a user (admin or not), and log in over HTTP.
    async fn start(is_admin: bool) -> Option<Harness> {
        let (base, db_url) = config()?;
        let db = PgPool::connect(&db_url)
            .await
            .expect("connect to app database");
        let suffix = unique();

        let client = Client::builder()
            .cookie_store(true)
            .build()
            .expect("build http client");

        let h = Harness {
            db,
            client,
            base,
            suffix,
        };
        let username = h.name("user");
        h.seed_user(&username, is_admin).await;
        h.login(&username, PASSWORD).await;
        Some(h)
    }

    /// A unique, cleanup-friendly name for a seeded entity of the given kind.
    fn name(&self, kind: &str) -> String {
        format!("{PREFIX}{kind}_{}", self.suffix)
    }

    async fn seed_user(&self, username: &str, is_admin: bool) {
        let hash = argon2_hash(PASSWORD).expect("hash password");
        sqlx::query(
            "INSERT INTO users (username, password, email, is_admin) VALUES ($1, $2, $3, $4)",
        )
        .bind(username)
        .bind(hash)
        .bind(format!("{username}@example.test"))
        .bind(is_admin)
        .execute(&self.db)
        .await
        .expect("seed user");
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn login(&self, username: &str, password: &str) {
        let resp = self
            .client
            .post(self.url("/session"))
            .form(&[("username", username), ("password", password)])
            .send()
            .await
            .expect("login request");
        assert!(resp.status().is_success(), "login HTTP status");
        let body: Value = resp.json().await.expect("login body");
        assert_eq!(body["success"], Value::Bool(true), "login not successful");
    }

    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.get(self.url(path))
    }

    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.post(self.url(path))
    }

    fn delete(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.delete(self.url(path))
    }

    /// Best-effort removal of everything this harness created. Runs after the
    /// assertions; on a panicking test the unique suffix keeps leftovers inert.
    async fn cleanup(&self) {
        let name_like = format!("{PREFIX}%_{}", self.suffix);
        let stmts = [
            "DELETE FROM case_definition_revisions r USING case_definitions cd \
             WHERE r.case_definition_id = cd.id AND cd.name LIKE $1",
            "DELETE FROM case_definitions WHERE name LIKE $1 \
             OR project_id IN (SELECT id FROM projects WHERE name LIKE $1)",
            "DELETE FROM users_projects \
             WHERE project_id IN (SELECT id FROM projects WHERE name LIKE $1) \
             OR user_id IN (SELECT id FROM users WHERE username LIKE $1)",
            "DELETE FROM projects WHERE name LIKE $1",
            "DELETE FROM users WHERE username LIKE $1",
        ];
        for stmt in stmts {
            let _ = sqlx::query(stmt).bind(&name_like).execute(&self.db).await;
        }
    }
}

/// Skip-aware test entry point: runs `body` with a fresh harness, then cleans up.
macro_rules! api_test {
    ($name:ident, admin = $admin:expr, |$h:ident| $body:block) => {
        #[tokio::test]
        async fn $name() {
            let Some($h) = Harness::start($admin).await else {
                eprintln!(
                    "skipping {}: set COMAP_TEST_BASE_URL and COMAP_TEST_APP_DATABASE_URL to run",
                    stringify!($name)
                );
                return;
            };
            let result = std::panic::AssertUnwindSafe(async { $body });
            let outcome = futures::FutureExt::catch_unwind(result).await;
            $h.cleanup().await;
            if let Err(panic) = outcome {
                std::panic::resume_unwind(panic);
            }
        }
    };
}

// Full mapping lifecycle: project → mapping → metadata → revisions → deletion.
api_test!(mapping_lifecycle, admin = true, |h| {
    let project = h.name("project");
    let mapping_name = h.name("mapping");

    // create project (admin only)
    let resp = h
        .post("/projects")
        .json(&json!({ "name": &project }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "create project");

    // create mapping, response body is the shortkey
    let resp = h
        .post("/mappings")
        .json(&json!({ "projectName": &project, "mappingName": &mapping_name }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "create mapping");
    let shortkey = resp.text().await.unwrap();
    assert!(!shortkey.is_empty(), "shortkey returned");

    // info reflects the created mapping
    let info: Value = h
        .get(&format!("/mappings/{shortkey}/info"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["mappingShortkey"], Value::String(shortkey.clone()));
    assert_eq!(info["mappingName"], Value::String(mapping_name.clone()));
    assert_eq!(info["projectName"], Value::String(project.clone()));

    // set + read metadata
    let meta = serde_json::json!({
        "system": "ICD10CM",
        "type": "codelist",
        "definition": "test definition",
        "projects": [project],
    });
    let resp = h
        .post(&format!("/mappings/{shortkey}/meta"))
        .json(&meta)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "set meta");
    let got_meta: Value = h
        .get(&format!("/mappings/{shortkey}/meta"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got_meta["system"], meta["system"]);
    assert_eq!(got_meta["definition"], meta["definition"]);

    // set + read description (raw string body)
    let description = "a described mapping";
    let resp = h
        .post(&format!("/mappings/{shortkey}/description"))
        .body(description)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "set description");
    let got_desc: String = h
        .get(&format!("/mappings/{shortkey}/description"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got_desc, description);

    // rename mapping
    let renamed = h.name("mapping-renamed");
    let resp = h
        .post(&format!("/mappings/{shortkey}/name"))
        .json(&json!({ "name": &renamed }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "rename mapping");

    // a mapping not in the latest format is rejected
    let resp = h
        .post(&format!("/mappings/{shortkey}/save-revision"))
        .json(&serde_json::json!({ "mapping": {}, "summary": "invalid" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid mapping"
    );

    // a mapping with a code in no concept is rejected
    let mut orphan = empty_mapping();
    orphan["vocabularies"] = serde_json::json!({"ICD10CM": {
        "custom": false,
        "versions": [{"version": "2024", "origin": "umls", "release": "2024AA"}],
    }});
    orphan["codes"] = serde_json::json!({"ICD10CM": {"A00": {
        "meanings": [{
            "enabled": true, "tag": null,
            "terms": [{"versions": ["2024"], "term": "t", "status": "active", "termType": null}],
        }],
    }}});
    let resp = h
        .post(&format!("/mappings/{shortkey}/save-revision"))
        .json(&serde_json::json!({ "mapping": orphan, "summary": "orphan" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "orphan code"
    );

    // save two revisions
    for summary in ["first", "second"] {
        let rev: Value = h
            .post(&format!("/mappings/{shortkey}/save-revision"))
            .json(&serde_json::json!({ "mapping": empty_mapping(), "summary": summary }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rev["summary"], Value::String(summary.to_string()));
    }

    // revisions list has both, latest version is the higher one
    let revisions: Vec<Value> = h
        .get(&format!("/mappings/{shortkey}/revisions"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(revisions.len(), 2, "two revisions");

    let latest: Value = h
        .get(&format!("/mappings/{shortkey}/latest-revision"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(latest["summary"], Value::String("second".to_string()));
    assert_eq!(
        latest["mapping"],
        empty_mapping(),
        "latest-revision mapping"
    );
    assert_eq!(
        latest["migration"],
        serde_json::json!([]),
        "nothing migrated"
    );
    let latest_version = latest["version"].as_i64().unwrap();
    assert!(
        revisions
            .iter()
            .all(|r| r["version"].as_i64().unwrap() <= latest_version),
        "latest-revision is the max version"
    );

    // project-scoped listings include the mapping and its latest revision
    let project_mappings: Vec<Value> = h
        .get(&format!("/projects/{project}/mappings"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        project_mappings
            .iter()
            .any(|m| m["mappingShortkey"] == Value::String(shortkey.clone())),
        "mapping listed under project"
    );

    let latest_revisions: HashMap<String, Value> = h
        .get(&format!("/projects/{project}/latest-mapping-revisions"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        latest_revisions.contains_key(&shortkey),
        "latest revision present for shortkey"
    );

    // delete mapping (soft delete) then it drops out of the project listing
    let resp = h
        .delete(&format!("/mappings/{shortkey}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "delete mapping");
    let after: Vec<Value> = h
        .get(&format!("/projects/{project}/mappings"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        after
            .iter()
            .all(|m| m["mappingShortkey"] != Value::String(shortkey.clone())),
        "deleted mapping no longer listed"
    );

    // delete project
    let resp = h
        .delete(&format!("/projects/{project}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "delete project");
});

// Protected endpoints reject unauthenticated requests with 403.
#[tokio::test]
async fn unauthenticated_is_forbidden() {
    let Some((base, _db)) = config() else {
        eprintln!("skipping unauthenticated_is_forbidden: environment not configured");
        return;
    };
    let client = Client::new(); // no cookie store, never logs in
    let resp = client.get(format!("{base}/projects")).send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

// A non-admin user cannot create or manage projects.
api_test!(non_admin_cannot_manage_projects, admin = false, |h| {
    let resp = h
        .post("/projects")
        .json(&json!({ "name": &h.name("project") }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::FORBIDDEN,
        "create project denied"
    );

    // and cannot list all users
    let resp = h.get("/users").send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "list users denied");
});

// Admin user administration: create, list, toggle admin, reset password.
api_test!(user_administration, admin = true, |h| {
    let new_user = h.name("member");

    let resp = h
        .post("/users")
        .json(&json!({ "username": new_user.as_str(), "password": PASSWORD, "email": "member@example.test" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "create user");

    // duplicate creation conflicts
    let resp = h
        .post("/users")
        .json(&json!({ "username": new_user.as_str(), "password": PASSWORD, "email": "member@example.test" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT, "duplicate user");

    let users: Vec<Value> = h.get("/users").send().await.unwrap().json().await.unwrap();
    assert!(
        users
            .iter()
            .any(|u| u["username"] == Value::String(new_user.clone())),
        "created user listed"
    );

    // promote to admin
    let resp = h
        .post("/users/admin")
        .json(&json!({ "username": new_user.as_str(), "isAdmin": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "set admin");

    // reset the password, then confirm the new one logs in on a fresh client
    let new_password = "another-password-456";
    let resp = h
        .post("/users/password")
        .json(&json!({ "username": new_user.as_str(), "password": new_password }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "set password");

    let fresh = Client::builder().cookie_store(true).build().unwrap();
    let body: Value = fresh
        .post(h.url("/session"))
        .form(&[("username", new_user.as_str()), ("password", new_password)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        body["success"],
        Value::Bool(true),
        "login with new password"
    );
});

// Project role assignment and the permission read endpoints.
api_test!(project_role_assignment, admin = true, |h| {
    let project = h.name("project");
    let member = h.name("member");

    h.post("/projects")
        .json(&json!({ "name": &project }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .expect("create project");

    h.seed_user(&member, false).await;

    // grant Editor
    let resp = h
        .post(&format!("/projects/{project}/user-role"))
        .json(&json!({ "username": member.as_str(), "role": "Editor" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "assign role");

    // project user-roles lists the member as Editor
    let roles: Vec<Value> = h
        .get(&format!("/projects/{project}/user-roles"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        roles
            .iter()
            .any(|r| r["user"]["username"] == Value::String(member.clone())
                && r["role"] == Value::String("Editor".to_string())),
        "member listed as Editor"
    );

    // the member's own permission endpoints reflect the grant
    let member_client = Client::builder().cookie_store(true).build().unwrap();
    let member_h = Harness {
        db: h.db.clone(),
        client: member_client,
        base: h.base.clone(),
        suffix: h.suffix.clone(),
    };
    member_h.login(&member, PASSWORD).await;

    let perms: HashMap<String, String> = member_h
        .get("/users/project-permissions")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(perms.get(&project), Some(&"Editor".to_string()));

    let one: Option<String> = member_h
        .get(&format!("/users/project-permission/{project}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one, Some("Editor".to_string()));

    // revoke the role
    let resp = h
        .post(&format!("/projects/{project}/user-role"))
        .json(&json!({ "username": member.as_str(), "role": null }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "revoke role");

    let perms: HashMap<String, String> = member_h
        .get("/users/project-permissions")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!perms.contains_key(&project), "role revoked");
});
