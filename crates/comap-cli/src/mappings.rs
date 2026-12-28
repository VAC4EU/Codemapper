use std::{
    fs::File,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use clap::Subcommand;
use comap_app::db::AppPool;
use comap_app::migration::Report;
use comap_app::model::Mapping;
use comap_app::remap::{Mode, RemapInput, RemapReport, vocabularies_up_to_date};
use comap_codes::CodesPool;
use serde::Serialize;

/// A line of the output of [`migrate_format`]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Migration {
    from_version: Option<i32>,
    migration: Report,
    saved_version: Option<i32>,
}

/// A line of the output of [`remap`]
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Remap {
    from_version: Option<i32>,
    /// `None` when the remap failed
    remap: Option<RemapReport>,
    /// `None` when the remap did not change the mapping
    saved_version: Option<i32>,
}

#[derive(Serialize)]
struct OutputLine<'a, T> {
    shortkey: &'a str,
    #[serde(flatten)]
    outcome: T,
    error: Option<String>,
}

/// JSON lines file with one outcome per mapping
struct Output {
    file: Option<File>,
    failed: usize,
}

impl Output {
    fn create(path: Option<&Path>) -> anyhow::Result<Self> {
        let file = path
            .map(|path| File::create(path).with_context(|| format!("create {}", path.display())))
            .transpose()?;
        Ok(Self { file, failed: 0 })
    }

    fn write<T: Serialize, R>(
        &mut self,
        shortkey: &str,
        outcome: T,
        result: anyhow::Result<R>,
    ) -> anyhow::Result<Option<R>> {
        let (result, error) = match result {
            Ok(result) => (Some(result), None),
            Err(err) => {
                self.failed += 1;
                tracing::error!("{shortkey}: {err:#}");
                (None, Some(format!("{err:#}")))
            }
        };
        if let Some(file) = &mut self.file {
            let line = OutputLine {
                shortkey,
                outcome,
                error,
            };
            serde_json::to_writer(&mut *file, &line)?;
            writeln!(file)?;
        }
        Ok(result)
    }
}

async fn ensure_user(app_pool: &AppPool, username: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        app_pool.user_exists(username).await?,
        "unknown user {username}"
    );
    Ok(())
}

/// Save the latest revision of each mapping that is not in the latest format
/// as a new revision in the latest format by `username`. `output` gets one
/// JSON line per mapping.
pub async fn migrate_format(
    app_pool: &AppPool,
    username: &str,
    project: Option<&str>,
    dry_run: bool,
    output: Option<&Path>,
) -> anyhow::Result<()> {
    ensure_user(app_pool, username).await?;
    let shortkeys = app_pool.mappings_with_outdated_format(project).await?;
    let mut output = Output::create(output)?;
    for (i, shortkey) in shortkeys.iter().enumerate() {
        tracing::info!("[{}/{}] {shortkey}", i + 1, shortkeys.len());
        let mut outcome = Migration::default();
        let result = migrate_mapping(app_pool, username, dry_run, shortkey, &mut outcome).await;
        output.write(shortkey, outcome, result)?;
    }
    tracing::info!(
        "{} mappings in an outdated format, {} migrated, {} failed",
        shortkeys.len(),
        shortkeys.len() - output.failed,
        output.failed
    );
    Ok(())
}

async fn migrate_mapping(
    app_pool: &AppPool,
    username: &str,
    dry_run: bool,
    shortkey: &str,
    outcome: &mut Migration,
) -> anyhow::Result<()> {
    let revision = app_pool
        .latest_revision(shortkey)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no revision"))?
        .into_latest()?;
    outcome.from_version = Some(revision.info.version);
    outcome.migration = revision.migration.clone();
    revision.mapping.check()?;
    for message in revision.migration.messages() {
        tracing::info!("{shortkey}: {message}");
    }
    if dry_run {
        return Ok(());
    }

    let mut tx = app_pool.begin().await?;
    let info = tx
        .save_migrated_revision(shortkey, username, &revision)
        .await?
        .ok_or_else(|| anyhow::anyhow!("another revision was saved meanwhile"))?;
    tx.commit().await?;
    outcome.saved_version = Some(info.version);
    tracing::info!(
        "{shortkey}: saved revision {} from revision {}",
        info.version,
        revision.info.version
    );
    Ok(())
}

/// Save the remap of the latest revision of each mapping in the latest format
/// to the versions of the vocabularies in the database as a new revision by
/// `username`, unless it is unchanged. Mappings whose vocabularies are as in
/// the database are skipped unless `force`, which also remaps mappings that
/// violate the invariants. `output` gets one JSON line per other mapping.
pub async fn remap(
    app_pool: &AppPool,
    codes: &CodesPool,
    username: &str,
    project: Option<&str>,
    dry_run: bool,
    force: bool,
    output: Option<&Path>,
) -> anyhow::Result<()> {
    ensure_user(app_pool, username).await?;
    let outdated = app_pool.mappings_with_outdated_format(project).await?;
    if !outdated.is_empty() {
        tracing::warn!(
            "skipping {} mappings in an outdated format, run `comap mappings migrate-format`",
            outdated.len()
        );
    }
    let shortkeys = app_pool.mappings_with_latest_format(project).await?;
    let mut output = Output::create(output)?;
    let (mut skipped, mut changed) = (0, 0);
    for (i, shortkey) in shortkeys.iter().enumerate() {
        tracing::info!("[{}/{}] {shortkey}", i + 1, shortkeys.len());
        let mut outcome = Remap::default();
        let result = remap_mapping(
            app_pool,
            codes,
            username,
            dry_run,
            force,
            shortkey,
            &mut outcome,
        )
        .await;
        if matches!(result, Ok(Remapped::UpToDate)) {
            skipped += 1;
            continue;
        }
        if output.write(shortkey, outcome, result)? == Some(Remapped::Changed) {
            changed += 1;
        }
    }
    tracing::info!(
        "{} mappings, {skipped} up to date, {changed} changed, {} failed",
        shortkeys.len(),
        output.failed
    );
    Ok(())
}

/// Print the remap of the mapping in `m1` to the mapping in `m2` as JSON, and
/// log its changes
pub fn remap_files(m1: &Path, m2: &Path) -> anyhow::Result<()> {
    let read = |path: &Path| -> anyhow::Result<Mapping> {
        let json =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&json).with_context(|| format!("parse {}", path.display()))
    };
    let (m3, report) = comap_app::remap::remap(&read(m1)?, &read(m2)?)?;
    for (v, changes) in report {
        for change in changes {
            eprintln!("{v}: {change}");
        }
    }
    println!("{}", serde_json::to_string_pretty(&m3)?);
    Ok(())
}

#[derive(PartialEq)]
enum Remapped {
    /// Not remapped, the vocabularies are as in the database
    UpToDate,
    Unchanged,
    Changed,
}

async fn remap_mapping(
    app_pool: &AppPool,
    codes: &CodesPool,
    username: &str,
    dry_run: bool,
    force: bool,
    shortkey: &str,
    outcome: &mut Remap,
) -> anyhow::Result<Remapped> {
    let revision = app_pool
        .latest_revision(shortkey)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no revision"))?
        .into_latest()?;
    outcome.from_version = Some(revision.info.version);
    let mut codes_conn = codes.acquire().await?;
    if !force {
        revision.mapping.check()?;
        if vocabularies_up_to_date(&mut codes_conn, &revision.mapping).await? {
            return Ok(Remapped::UpToDate);
        }
    }
    let input = RemapInput::load(&mut codes_conn, &revision.mapping).await?;
    let (remapped, report) = input.remap(&revision.mapping, Mode::Migration)?;
    outcome.remap = Some(report.clone());
    remapped.check()?;
    tracing::info!("{shortkey}: {}", report.summary());
    for line in report.lines() {
        tracing::info!("{shortkey}: {line}");
    }
    if remapped == revision.mapping {
        return Ok(Remapped::Unchanged);
    }
    if dry_run {
        return Ok(Remapped::Changed);
    }

    let mut tx = app_pool.begin().await?;
    let (version, _) = tx
        .insert_revision_after(
            shortkey,
            username,
            &serde_json::to_string(&remapped)?,
            &report.revision_summary(),
            Some(revision.info.version),
        )
        .await?
        .ok_or_else(|| anyhow::anyhow!("another revision was saved meanwhile"))?;
    tx.commit().await?;
    outcome.saved_version = Some(version);
    tracing::info!(
        "{shortkey}: saved revision {version} from revision {}",
        revision.info.version
    );
    Ok(Remapped::Changed)
}

#[derive(Subcommand)]
pub enum Command {
    /// Save the latest revision of each mapping that is not in the latest
    /// format as a new revision in the latest format
    MigrateFormat {
        /// User to author the new revisions
        #[clap(long)]
        user: String,
        /// Only the mappings of this project
        #[clap(long)]
        project: Option<String>,
        /// Only report the migrations without saving them
        #[clap(long)]
        dry_run: bool,
        /// Write the changes of each mapping as JSON lines to this file
        #[clap(long)]
        output: Option<PathBuf>,
    },
    /// Save the remap of the latest revision of each mapping in the latest
    /// format to the versions of the vocabularies in the database as a new
    /// revision
    Remap {
        /// User to author the new revisions
        #[clap(long, required_unless_present = "m1")]
        user: Option<String>,
        /// Only the mappings of this project
        #[clap(long)]
        project: Option<String>,
        /// Only report the remaps without saving them
        #[clap(long)]
        dry_run: bool,
        /// Remap the mappings whose vocabularies are as in the database, too,
        /// and those that violate the invariants of the format
        #[clap(long)]
        force: bool,
        /// Write the changes of each mapping as JSON lines to this file
        #[clap(long)]
        output: Option<PathBuf>,
        /// Instead, print the remap of this mapping file to `--m2` as JSON
        #[clap(
            long,
            requires = "m2",
            conflicts_with_all = ["user", "project", "dry_run", "force", "output"]
        )]
        m1: Option<PathBuf>,
        /// The mapping file of the server for `--m1`
        #[clap(long, requires = "m1")]
        m2: Option<PathBuf>,
    },
}

impl Command {
    pub async fn dispatch(self, app_pool: &AppPool, codes: &CodesPool) -> anyhow::Result<()> {
        match self {
            Self::MigrateFormat {
                user,
                project,
                dry_run,
                output,
            } => {
                migrate_format(
                    app_pool,
                    &user,
                    project.as_deref(),
                    dry_run,
                    output.as_deref(),
                )
                .await
            }
            Self::Remap {
                m1: Some(m1),
                m2: Some(m2),
                ..
            } => remap_files(&m1, &m2),
            Self::Remap {
                user,
                project,
                dry_run,
                force,
                output,
                ..
            } => {
                let user = user.context("--user is required")?;
                remap(
                    app_pool,
                    codes,
                    &user,
                    project.as_deref(),
                    dry_run,
                    force,
                    output.as_deref(),
                )
                .await
            }
        }
    }
}
