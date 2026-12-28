//! Compares the CSV code lists of all mappings between a Java CodeMapper server
//! and the Rust comap-ng server.
//!
//! Usage: compare_code_lists [--no-descendants] <JAVA_URL> <RUST_URL> [PROJECT...]
//! Example: compare_code_lists http://localhost:8080/api http://localhost:3000 user pass
//!
//! Without projects, all projects of the user are compared. With
//! `--no-descendants`, mappings that include descendant codes are skipped. The
//! CSVs and a report per mapping are written to `$TMPDIR/compare_code_lists`.

use std::collections::{BTreeMap, BTreeSet};

use reqwest::{Client, StatusCode};

/// Java's concept of codes without concept, not in UMLS
const CUSTOM_CUI: &str = "C0000000";

/// Columns that depend on the concept a code is listed with. Java lists one
/// concept per code, Rust lists all of them in `concepts`.
const CONCEPT_COLUMNS: &[&str] = &["concept", "concept_name", "concepts"];

/// Columns that are not compared
const IGNORED_COLUMNS: &[&str] = &["origin", "code_name"];

/// Coding system and code
type Key = (String, String);

struct CodeList {
    columns: Vec<String>,
    rows: BTreeMap<Key, BTreeMap<String, String>>,
    duplicates: Vec<Key>,
}

enum Fetched {
    Csv(String),
    NotFound,
}

#[derive(Default)]
struct Summary {
    same: usize,
    different: usize,
    errors: usize,
    skipped: usize,
    /// Number of differences by category over all mappings
    categories: BTreeMap<String, usize>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (flags, args): (Vec<String>, Vec<String>) = std::env::args()
        .skip(1)
        .partition(|arg| arg.starts_with("--"));
    let mut no_descendants = false;
    for flag in &flags {
        match flag.as_str() {
            "--no-descendants" => no_descendants = true,
            _ => anyhow::bail!("unknown option {flag}"),
        }
    }
    let mut args = args.into_iter();
    let java = args.next().expect("JAVA_URL required");
    let rust = args.next().expect("RUST_URL required");
    let username = std::env::var("CODEMAPPER_USER").expect("CODEMAPPER_USERNAME env var required");
    let password =
        std::env::var("CODEMAPPER_PASSWORD").expect("CODEMAPPER_PASSWORD env var required");
    let mut projects: Vec<String> = args.collect();

    let java_client = login(
        &format!("{java}/authentification/login"),
        &username,
        &password,
    )
    .await?;
    let rust_client = login(&format!("{rust}/session"), &username, &password).await?;

    if projects.is_empty() {
        let roles = get_json(
            &java_client,
            format!("{java}/persistency/user/project-permissions"),
        )
        .await?;
        projects = roles
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        projects.sort();
    }

    let out_dir = std::env::temp_dir().join("compare_code_lists");
    let (java_dir, rust_dir, diff_dir) = (
        out_dir.join("java"),
        out_dir.join("rust"),
        out_dir.join("diff"),
    );
    for dir in [&java_dir, &rust_dir, &diff_dir] {
        std::fs::create_dir_all(dir)?;
    }

    let mut summary = Summary::default();
    for project in &projects {
        let mappings = get_json(
            &java_client,
            format!("{java}/persistency/projects/{project}/mappings"),
        )
        .await?;
        for m in mappings.as_array().cloned().unwrap_or_default() {
            let shortkey = m["mappingShortkey"].as_str().unwrap_or_default();
            let name = m["mappingName"].as_str().unwrap_or(shortkey);
            let label = format!("{project}/{name} ({shortkey})");
            if no_descendants {
                match includes_descendants(&java_client, &java, shortkey).await {
                    Ok(false) => {}
                    Ok(true) => {
                        println!("SKIP {label}: includes descendants");
                        summary.skipped += 1;
                        continue;
                    }
                    Err(e) => {
                        println!("ERR  {label} (java revision): {e}");
                        summary.errors += 1;
                        continue;
                    }
                }
            }
            let (java_csv, rust_csv) = match (
                get_code_list_csv(
                    &java_client,
                    &format!("{java}/code-mapper/code-lists-csv"),
                    project,
                    shortkey,
                )
                .await,
                get_code_list_csv(
                    &rust_client,
                    &format!("{rust}/mappings/code-lists-csv"),
                    project,
                    shortkey,
                )
                .await,
            ) {
                (Ok(Fetched::NotFound), Ok(Fetched::NotFound)) => {
                    println!("SKIP {label}: no revision");
                    summary.skipped += 1;
                    continue;
                }
                (Err(e), _) => {
                    println!("ERR  {label} (java): {e}");
                    summary.errors += 1;
                    continue;
                }
                (_, Err(e)) => {
                    println!("ERR  {label} (rust): {e}");
                    summary.errors += 1;
                    continue;
                }
                (Ok(Fetched::NotFound), Ok(Fetched::Csv(_))) => {
                    println!("ERR  {label}: not found in java only");
                    summary.errors += 1;
                    continue;
                }
                (Ok(Fetched::Csv(_)), Ok(Fetched::NotFound)) => {
                    println!("ERR  {label}: not found in rust only");
                    summary.errors += 1;
                    continue;
                }
                (Ok(Fetched::Csv(java_csv)), Ok(Fetched::Csv(rust_csv))) => (java_csv, rust_csv),
            };
            std::fs::write(java_dir.join(format!("{shortkey}.csv")), &java_csv)?;
            std::fs::write(rust_dir.join(format!("{shortkey}.csv")), &rust_csv)?;

            let (java_list, rust_list) = match (parse(&java_csv), parse(&rust_csv)) {
                (Err(e), _) => {
                    println!("ERR  {label} (java CSV): {e}");
                    summary.errors += 1;
                    continue;
                }
                (_, Err(e)) => {
                    println!("ERR  {label} (rust CSV): {e}");
                    summary.errors += 1;
                    continue;
                }
                (Ok(java_list), Ok(rust_list)) => (java_list, rust_list),
            };

            let differences = compare(&java_list, &rust_list);
            let diff_path = diff_dir.join(format!("{shortkey}.diff"));
            if differences.is_empty() {
                println!("OK   {label}: {} codes", java_list.rows.len());
                summary.same += 1;
                std::fs::remove_file(&diff_path).ok();
                continue;
            }
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            let mut report = String::new();
            for (category, line) in &differences {
                *counts.entry(category).or_default() += 1;
                *summary.categories.entry(category.clone()).or_default() += 1;
                report += &format!("{category}: {line}\n");
            }
            std::fs::write(&diff_path, report)?;
            let counts = counts
                .iter()
                .map(|(category, n)| format!("{n} {category}"))
                .collect::<Vec<_>>()
                .join(", ");
            println!("DIFF {label}: {counts}");
            summary.different += 1;
        }
    }

    println!(
        "\n{} same, {} different, {} errors, {} skipped",
        summary.same, summary.different, summary.errors, summary.skipped
    );
    for (category, n) in &summary.categories {
        println!("  {n:6} {category}");
    }
    println!("Reports in {}", out_dir.display());
    if summary.different > 0 || summary.errors > 0 {
        std::process::exit(1);
    }
    Ok(())
}

async fn login(url: &str, username: &str, password: &str) -> anyhow::Result<Client> {
    let client = Client::builder().cookie_store(true).build()?;
    let status = client
        .post(url)
        .form(&[("username", username), ("password", password)])
        .send()
        .await?
        .status();
    anyhow::ensure!(status.is_success(), "login at {url} failed: {status}");
    Ok(client)
}

async fn get_json(client: &Client, url: String) -> anyhow::Result<serde_json::Value> {
    let resp = client.get(&url).send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    anyhow::ensure!(status.is_success(), "{url}: {status}: {text}");
    serde_json::from_str(&text).map_err(|err| anyhow::anyhow!("{url}: {err}: {text}"))
}

async fn get_code_list_csv(
    client: &Client,
    url: &str,
    project: &str,
    shortkey: &str,
) -> anyhow::Result<Fetched> {
    let resp = client
        .get(url)
        .query(&[
            ("project", project),
            ("mappings", shortkey),
            ("content", "codelist"),
            ("filename", shortkey),
        ])
        .send()
        .await?;
    let status = resp.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(Fetched::NotFound);
    }
    let text = resp.text().await?;
    anyhow::ensure!(status.is_success(), "{status}: {text}");
    Ok(Fetched::Csv(text))
}

/// Whether the latest revision includes descendant codes, false if there is
/// no revision
async fn includes_descendants(client: &Client, base: &str, shortkey: &str) -> anyhow::Result<bool> {
    let url = format!("{base}/persistency/mapping/{shortkey}/latest-revision");
    let resp = client.get(&url).send().await?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(false);
    }
    anyhow::ensure!(resp.status().is_success(), "{url}: {}", resp.status());
    let revision: serde_json::Value = resp.json().await?;
    let mapping = match revision.get("mappingJson").and_then(|v| v.as_str()) {
        Some(text) => serde_json::from_str(text)?,
        None => revision["mapping"].clone(),
    };
    Ok(mapping
        .pointer("/meta/includeDescendants")
        .and_then(|v| v.as_bool())
        .unwrap_or(false))
}

fn parse(text: &str) -> anyhow::Result<CodeList> {
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    let columns: Vec<String> = reader.headers()?.iter().map(str::to_owned).collect();
    let index = |name: &str| {
        columns
            .iter()
            .position(|c| c == name)
            .ok_or_else(|| anyhow::anyhow!("missing column {name}"))
    };
    let (system, code) = (index("coding_system")?, index("code")?);
    let mut rows = BTreeMap::new();
    let mut duplicates = Vec::new();
    for record in reader.records() {
        let record = record?;
        let key = (record[system].to_owned(), record[code].to_owned());
        let row = columns
            .iter()
            .cloned()
            .zip(record.iter().map(str::to_owned))
            .collect();
        if rows.insert(key.clone(), row).is_some() {
            duplicates.push(key);
        }
    }
    Ok(CodeList {
        columns,
        rows,
        duplicates,
    })
}

/// Differences as category and description
fn compare(java: &CodeList, rust: &CodeList) -> Vec<(String, String)> {
    let mut res = Vec::new();
    let java_columns: BTreeSet<&String> = java.columns.iter().collect();
    let rust_columns: BTreeSet<&String> = rust.columns.iter().collect();
    for column in java_columns.difference(&rust_columns) {
        if !CONCEPT_COLUMNS.contains(&column.as_str())
            && !IGNORED_COLUMNS.contains(&column.as_str())
        {
            res.push(("column missing in rust".into(), column.to_string()));
        }
    }
    for column in rust_columns.difference(&java_columns) {
        if !CONCEPT_COLUMNS.contains(&column.as_str())
            && !IGNORED_COLUMNS.contains(&column.as_str())
        {
            res.push(("column only in rust".into(), column.to_string()));
        }
    }
    let columns: Vec<&String> = java_columns
        .intersection(&rust_columns)
        .filter(|c| {
            !CONCEPT_COLUMNS.contains(&c.as_str()) && !IGNORED_COLUMNS.contains(&c.as_str())
        })
        .copied()
        .collect();

    for (voc, code) in &java.duplicates {
        res.push(("duplicate in java".into(), format!("{voc} {code}")));
    }
    for (voc, code) in &rust.duplicates {
        res.push(("duplicate in rust".into(), format!("{voc} {code}")));
    }

    for (key @ (voc, code), java_row) in &java.rows {
        let Some(rust_row) = rust.rows.get(key) else {
            res.push(("missing in rust".into(), format!("{voc} {code}")));
            continue;
        };
        for column in &columns {
            let (java_value, rust_value) = (&java_row[*column], &rust_row[*column]);
            if java_value != rust_value {
                res.push((
                    format!("column {column}"),
                    format!("{voc} {code}: java {java_value:?}, rust {rust_value:?}"),
                ));
            }
        }
        let java_cui = java_row.get("concept").map(String::as_str).unwrap_or("");
        if java_cui.is_empty() || java_cui == "-" {
            continue;
        }
        let rust_cuis = rust_row
            .get("concepts")
            .or_else(|| rust_row.get("concept"))
            .map(String::as_str)
            .unwrap_or("");
        if java_cui == CUSTOM_CUI {
            if !rust_cuis.is_empty() {
                res.push((
                    "concept".into(),
                    format!("{voc} {code}: java without concept, rust [{rust_cuis}]"),
                ));
            }
        } else if !rust_cuis.split(' ').any(|cui| cui == java_cui) {
            res.push((
                "concept".into(),
                format!("{voc} {code}: java {java_cui} not in rust [{rust_cuis}]"),
            ));
        }
    }
    for (voc, code) in rust.rows.keys().filter(|key| !java.rows.contains_key(*key)) {
        res.push(("only in rust".into(), format!("{voc} {code}")));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences() {
        let java = parse(
            "coding_system,code,code_name,concept,concept_name,tags\n\
             ICD10CM,A00,Cholera,C1,one,narrow\n\
             ICD10CM,A01,Typhoid fever,C2,two,\n\
             ICD10CM,A02,Other,C3,three,\n",
        )
        .unwrap();
        let rust = parse(
            "coding_system,code,code_name,concept,concept_name,concepts,tags\n\
             ICD10CM,A01,Typhoid,C1,one,C1 C2,possible\n\
             ICD10CM,A00,Cholera,C9,nine,C9,narrow\n\
             ICD10CM,A03,New,C4,four,C4,\n",
        )
        .unwrap();
        let mut categories: Vec<String> = compare(&java, &rust)
            .into_iter()
            .map(|(category, _)| category)
            .collect();
        categories.sort();
        assert_eq!(
            categories,
            ["column tags", "concept", "missing in rust", "only in rust"]
        );
    }
}
