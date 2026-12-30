//! The import plan in the vocabularies directory:
//!
//! - `umls.csv`, then `non-umls.csv`: the vocabularies, in the order of the import
//! - `non-umls/NAME@VERSION/`: the script of each non-UMLS vocabulary, which
//!   writes its tables
//! - `non-umls/series.csv`: the descriptions of the series without a UMLS version
//! - `changed-meaning.csv`: the codes whose meaning changed

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use anyhow::Context as _;

pub mod align;
pub mod vocabulary_dir;

use crate::umls::read::{SourceInfo, read_current_sources};
use align::Alignment;
use comap_codes::{
    CodesConn, CodesPool, CodesTx, Vocabulary, VocabularyId, VocabularyOrigin,
    db::vocabulary::{StepStats, VocabularyStats},
};
use comap_shared::SeriesName;
use vocabulary_dir::VocabularyDir;
const UMLS_FILE: &str = "umls.csv";
const NON_UMLS_FILE: &str = "non-umls.csv";
const CHANGED_MEANING_FILE: &str = "changed-meaning.csv";
const SERIES_FILE: &str = "series.csv";
const UMLS_DIR: &str = "umls";
const NON_UMLS_DIR: &str = "non-umls";

/// The vocabularies directory and its configuration files.
#[derive(Default)]
pub struct Vocabularies {
    dir: PathBuf,
    vocabularies: Vec<Vocabulary>,
    /// number of the version within its series, 1 for the oldest
    positions: HashMap<Vocabulary, u32>,
    sources: HashMap<Vocabulary, Source>,
    /// The codes whose meaning differs from the latest older version of the
    /// series that has them
    meaning_changes: BTreeMap<Vocabulary, Vec<String>>,
    /// Of the series without a UMLS version, which has its own description
    descriptions: BTreeMap<SeriesName, String>,
}

enum Source {
    Umls {
        release: String,
    },
    NonUmls {
        /// bumped to import the vocabulary again
        revision: u32,
        /// the only vocabularies the alignment may assign to
        targets: Vec<Vocabulary>,
    },
}

/// The selected vocabularies that are not up to date, in the order of the files
struct Plan<'a> {
    todos: Vec<Todo<'a>>,
    /// in the database before the run
    present: BTreeSet<Vocabulary>,
}

impl Plan<'_> {
    /// A target of a non-UMLS vocabulary has to be in the database already, or be
    /// imported by this run before the vocabulary needing it.
    fn check_targets(&self) -> anyhow::Result<()> {
        let mut available: BTreeSet<&Vocabulary> = self.present.iter().collect();
        for todo in &self.todos {
            if let Source::NonUmls { targets, .. } = todo.source {
                for target in targets {
                    anyhow::ensure!(
                        available.contains(target),
                        "{} targets {target}, which is neither imported nor in this run before it",
                        todo.vocabulary,
                    );
                }
            }
            available.insert(todo.vocabulary);
        }
        Ok(())
    }

    /// The alignment script reads the targets from the database, where a
    /// dry run does not commit them
    fn check_dry_run_targets(&self) -> anyhow::Result<()> {
        let changed: BTreeMap<&Vocabulary, bool> = self
            .todos
            .iter()
            .map(|todo| (todo.vocabulary, !todo.is_reimport()))
            .collect();
        for todo in &self.todos {
            let Source::NonUmls { targets, .. } = todo.source else {
                continue;
            };
            for target in targets {
                let Some(&changed) = changed.get(target) else {
                    continue;
                };
                anyhow::ensure!(
                    self.present.contains(target),
                    "{} targets {target}, which is not in the database: import {target} first",
                    todo.vocabulary,
                );
                if changed {
                    tracing::warn!(
                        "{} targets {target}: the dry run aligns to {target} as in the database",
                        todo.vocabulary,
                    );
                }
            }
        }
        Ok(())
    }
}

/// A vocabulary to import
struct Todo<'a> {
    vocabulary: &'a Vocabulary,
    source: &'a Source,
    /// what the imported vocabulary records, for non-UMLS vocabularies with its
    /// targets' fingerprints
    origin: VocabularyOrigin,
    /// the vocabulary in the database imported from other inputs
    replaces: Option<Replaced>,
}

impl Todo<'_> {
    /// Imports again what the database has from the same inputs
    fn is_reimport(&self) -> bool {
        self.replaces
            .as_ref()
            .is_some_and(|replaced| replaced.origin.fingerprint() == self.origin.fingerprint())
    }
}

/// What an import writes
enum Input<'a> {
    Umls { release: &'a str },
    NonUmls { alignment: Alignment },
}

/// A vocabulary in the database that an import deletes
struct Replaced {
    id: VocabularyId,
    origin: VocabularyOrigin,
}

impl std::fmt::Display for Todo<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let vocabulary = self.vocabulary;
        match self.source {
            Source::Umls { release } => write!(f, "umls {release}  {vocabulary}")?,
            Source::NonUmls { revision, .. } => {
                write!(f, "non-umls     {vocabulary} revision {revision}")?
            }
        }
        if let Some(replaced) = &self.replaces {
            write!(f, " (replaces {})", replaced.origin)?;
        }
        Ok(())
    }
}

/// Import the vocabularies described by umls.csv and non-umls.csv of the vocabularies directory
#[derive(clap::Args)]
pub struct Args {
    /// Vocabularies to import (NAME@VERSION); all of them if none is given
    vocabularies: Vec<Vocabulary>,
    /// Directory holding umls.csv, non-umls.csv, umls/ and non-umls/
    #[clap(long, default_value = "vocabularies")]
    dir: PathBuf,
    /// Skip the confirmation prompt
    #[clap(long)]
    yes: bool,
    /// Only align the non-UMLS vocabularies, without importing any vocabulary
    #[clap(long)]
    align_only: bool,
    /// Import also the vocabularies that are up to date
    #[clap(long)]
    reimport: bool,
    /// Import, print the stats and roll back
    #[clap(long, conflicts_with = "align_only")]
    dry_run: bool,
}

impl Args {
    pub async fn dispatch(self, pool: CodesPool, database_url: String) -> anyhow::Result<()> {
        let options = ImportOptions {
            vocabularies: self.vocabularies,
            yes: self.yes,
            align_only: self.align_only,
            reimport: self.reimport,
            dry_run: self.dry_run,
            database_url,
        };
        Vocabularies::load(&self.dir)?.import(&pool, &options).await
    }
}

pub struct ImportOptions {
    /// the vocabularies to import; all of them if empty
    pub vocabularies: Vec<Vocabulary>,
    pub yes: bool,
    pub align_only: bool,
    /// imports also the vocabularies that are up to date
    pub reimport: bool,
    /// prints the stats and rolls back
    pub dry_run: bool,
    /// for the alignment scripts
    pub database_url: String,
}

impl Vocabularies {
    /// Reads the configuration files, and checks everything that needs no
    /// database.
    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct UmlsRow {
            vocabulary: String,
            version: String,
            position: u32,
            release: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct NonUmlsRow {
            vocabulary: String,
            version: String,
            position: u32,
            revision: u32,
            assign_targets: String,
        }
        let mut res = Vocabularies {
            dir: dir.to_owned(),
            ..Default::default()
        };
        for (at, row) in read_rows::<UmlsRow>(&dir.join(UMLS_FILE))? {
            let vocabulary = Vocabulary::new(&row.vocabulary, &row.version);
            let source = Source::Umls {
                release: row.release,
            };
            res.add(&at, vocabulary, row.position, source)?;
        }
        for (at, row) in read_rows::<NonUmlsRow>(&dir.join(NON_UMLS_FILE))? {
            let vocabulary = Vocabulary::new(&row.vocabulary, &row.version);
            anyhow::ensure!(row.revision >= 1, "{at}: {vocabulary} with revision 0");
            let targets = row
                .assign_targets
                .split_whitespace()
                .map(str::parse)
                .collect::<anyhow::Result<_>>()
                .context(at.clone())?;
            let source = Source::NonUmls {
                revision: row.revision,
                targets,
            };
            res.add(&at, vocabulary, row.position, source)?;
        }
        res.meaning_changes = read_meaning_changes(dir, &res.sources)?;
        res.descriptions = read_descriptions(&dir.join(NON_UMLS_DIR).join(SERIES_FILE))?;
        res.validate()?;
        Ok(res)
    }

    fn add(
        &mut self,
        at: &str,
        vocabulary: Vocabulary,
        position: u32,
        source: Source,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.sources.contains_key(&vocabulary),
            "{at}: {vocabulary} is listed twice",
        );
        self.vocabularies.push(vocabulary.clone());
        self.positions.insert(vocabulary.clone(), position);
        self.sources.insert(vocabulary, source);
        Ok(())
    }

    fn validate(&self) -> anyhow::Result<()> {
        self.check_positions()?;
        self.check_descriptions()?;
        for (position, vocabulary) in self.vocabularies.iter().enumerate() {
            let Source::NonUmls { targets, .. } = &self.sources[vocabulary] else {
                continue;
            };
            VocabularyDir::open(&self.dir_of(vocabulary))?;
            for target in targets {
                if let Some(found) = self.vocabularies.iter().position(|v| v == target) {
                    anyhow::ensure!(
                        found < position,
                        "{vocabulary}: its target {target} is imported after it — move it up in {}",
                        self.dir.join(NON_UMLS_FILE).display(),
                    );
                }
            }
        }
        Ok(())
    }

    /// The positions of every series are 1, 2, 3, … without gaps or duplicates
    fn check_positions(&self) -> anyhow::Result<()> {
        let mut series_positions: BTreeMap<&SeriesName, Vec<u32>> = BTreeMap::new();
        for vocabulary in &self.vocabularies {
            series_positions
                .entry(&vocabulary.series)
                .or_default()
                .push(self.positions[vocabulary]);
        }
        for (series, mut positions) in series_positions {
            positions.sort();
            anyhow::ensure!(
                positions.iter().copied().eq(1..=positions.len() as u32),
                "{}: the positions of {series} are {positions:?}, not 1 to {}",
                self.config_files(),
                positions.len(),
            );
        }
        Ok(())
    }

    /// Exactly the series without a UMLS version have a description
    fn check_descriptions(&self) -> anyhow::Result<()> {
        let umls: BTreeSet<&SeriesName> = self.umls().map(|(_, v)| &v.series).collect();
        let expected: BTreeSet<&SeriesName> = self
            .vocabularies
            .iter()
            .map(|v| &v.series)
            .filter(|series| !umls.contains(series))
            .collect();
        let path = self.dir.join(NON_UMLS_DIR).join(SERIES_FILE);
        for series in &expected {
            anyhow::ensure!(
                self.descriptions.contains_key(*series),
                "{}: no description of {series}",
                path.display(),
            );
        }
        for series in self.descriptions.keys() {
            anyhow::ensure!(
                !umls.contains(series),
                "{}: the description of {series} comes from UMLS",
                path.display(),
            );
            anyhow::ensure!(
                expected.contains(series),
                "{}: {series} is not in {NON_UMLS_FILE}",
                path.display(),
            );
        }
        Ok(())
    }

    /// Sets the descriptions of the series that are in the database, and
    /// returns them
    pub async fn write_descriptions(
        &self,
        codes_tx: &mut CodesTx,
    ) -> anyhow::Result<Vec<SeriesName>> {
        let mut written = codes_tx.list_series().await?;
        written.retain(|series| self.descriptions.contains_key(series));
        for series in &written {
            codes_tx
                .set_series_description(series, &self.descriptions[series])
                .await?;
        }
        Ok(written)
    }

    /// The position of a listed vocabulary, or the one a new version of its
    /// series takes
    fn position_or_next(&self, vocabulary: &Vocabulary) -> u32 {
        self.positions.get(vocabulary).copied().unwrap_or_else(|| {
            self.vocabularies
                .iter()
                .filter(|v| v.series == vocabulary.series)
                .count() as u32
                + 1
        })
    }

    /// Every vocabulary, the versions of a series latest first
    fn latest_first(&self) -> Vec<Vocabulary> {
        let mut vocabularies = self.vocabularies.clone();
        vocabularies.sort_by_key(|v| std::cmp::Reverse(self.positions[v]));
        vocabularies
    }

    fn config_files(&self) -> String {
        format!(
            "{} and {}",
            self.dir.join(UMLS_FILE).display(),
            self.dir.join(NON_UMLS_FILE).display()
        )
    }

    pub fn umls(&self) -> impl Iterator<Item = (&str, &Vocabulary)> {
        self.vocabularies
            .iter()
            .filter_map(|vocabulary| match &self.sources[vocabulary] {
                Source::Umls { release } => Some((release.as_str(), vocabulary)),
                Source::NonUmls { .. } => None,
            })
    }

    fn dir_of(&self, vocabulary: &Vocabulary) -> PathBuf {
        self.dir.join(NON_UMLS_DIR).join(vocabulary.to_string())
    }

    /// Imports what the database does not have yet, and replaces what it has
    /// from other inputs, in the order of the files.
    pub async fn import(&self, pool: &CodesPool, options: &ImportOptions) -> anyhow::Result<()> {
        let mut selected = self.select(&options.vocabularies)?;
        if options.align_only {
            selected
                .retain(|vocabulary| matches!(self.sources[vocabulary], Source::NonUmls { .. }));
        }
        let mut codes_conn = pool.acquire().await?;
        self.check_listed(&mut codes_conn).await?;
        let mut codes_tx = pool.begin().await?;
        codes_tx
            .set_vocabulary_positions(&self.latest_first())
            .await?;
        codes_tx.commit().await?;
        let plan = self
            .plan(&mut codes_conn, &selected, options.reimport)
            .await?;
        if plan.todos.is_empty() {
            println!("nothing to import");
            if options.dry_run {
                return Ok(());
            }
            let mut codes_tx = pool.begin().await?;
            self.write_descriptions(&mut codes_tx).await?;
            codes_tx.commit().await?;
            return self.sync_meaning_changes(pool).await;
        }
        plan.check_targets()?;
        if options.dry_run {
            plan.check_dry_run_targets()?;
        }
        self.confirm(&plan, options.yes || options.dry_run)?;
        if !options.dry_run {
            self.create_series(pool, &plan.todos).await?;
        }
        for todo in &plan.todos {
            self.import_todo(pool, todo, options)
                .await
                .with_context(|| format!("import {}", todo.vocabulary))?;
        }
        if options.dry_run {
            return Ok(());
        }
        self.sync_meaning_changes(pool).await
    }

    async fn plan(
        &self,
        codes_conn: &mut CodesConn,
        selected: &BTreeSet<Vocabulary>,
        reimport: bool,
    ) -> anyhow::Result<Plan<'_>> {
        let mut present = BTreeSet::new();
        // Of the vocabularies before this one, as they will be after the run
        let mut fingerprints: BTreeMap<Vocabulary, Option<String>> = BTreeMap::new();
        let mut todos = Vec::new();
        let mut stale = Vec::new(); // up-to-date revision but targets changed since import, not reimported
        for vocabulary in &self.vocabularies {
            let source = &self.sources[vocabulary];
            let found = codes_conn.find_vocabulary_origin(vocabulary).await?;
            if found.is_some() {
                present.insert(vocabulary.clone());
            }
            let origin = origin(codes_conn, source, &fingerprints).await?;
            let current = found.as_ref().map(|(_, origin)| origin);
            let up_to_date = current.is_some_and(|c| c.fingerprint() == origin.fingerprint());
            let import = selected.contains(vocabulary) && (reimport || !up_to_date);
            if up_to_date
                && !import
                && let (
                    Some(VocabularyOrigin::NonUmls {
                        targets: current_targets,
                        ..
                    }),
                    VocabularyOrigin::NonUmls { targets, .. },
                ) = (current, &origin)
                && current_targets != targets
            {
                stale.push(vocabulary.to_string());
            }
            let fingerprint = if import {
                Some(origin.fingerprint())
            } else {
                current.map(VocabularyOrigin::fingerprint)
            };
            fingerprints.insert(vocabulary.clone(), fingerprint);
            if !import {
                continue;
            }
            let replaces = found.map(|(id, origin)| Replaced { id, origin });
            todos.push(Todo {
                vocabulary,
                source,
                origin,
                replaces,
            });
        }
        anyhow::ensure!(
            stale.is_empty(),
            "the targets of {} changed since they were imported — bump their revision in {}",
            stale.join(", "),
            self.dir.join(NON_UMLS_FILE).display(),
        );
        Ok(Plan { todos, present })
    }

    /// Shows the plan, and asks unless `yes`
    fn confirm(&self, plan: &Plan, yes: bool) -> anyhow::Result<()> {
        let Plan { todos, present } = plan;
        let replaced = todos
            .iter()
            .filter(|todo| present.contains(todo.vocabulary))
            .count();
        println!(
            "{} vocabularies to import ({} up to date):",
            todos.len(),
            present.len() - replaced,
        );
        for todo in todos {
            println!("  {todo}");
        }
        for todo in todos {
            if let Some(newer) = self.newer_present(todo.vocabulary, present) {
                println!("  {} is older than {newer}", todo.vocabulary);
            }
        }
        if !yes {
            let answer = crate::ask("Confirm? (y/N) ")?;
            anyhow::ensure!(answer.trim() == "y", "not confirmed");
        }
        Ok(())
    }

    /// The series of the vocabularies to import, with their descriptions
    async fn create_series(&self, pool: &CodesPool, todos: &[Todo<'_>]) -> anyhow::Result<()> {
        let mut codes_tx = pool.begin().await?;
        for todo in todos {
            codes_tx
                .ensure_vocabulary_series(&todo.vocabulary.series)
                .await?;
        }
        self.write_descriptions(&mut codes_tx).await?;
        codes_tx.commit().await?;
        Ok(())
    }

    async fn import_todo(
        &self,
        pool: &CodesPool,
        todo: &Todo<'_>,
        options: &ImportOptions,
    ) -> anyhow::Result<()> {
        let input = match todo.source {
            Source::Umls { release } => Input::Umls { release },
            Source::NonUmls { targets, .. } => {
                let dir = VocabularyDir::open(&self.dir_of(todo.vocabulary))?;
                dir.generate(&options.database_url).await?;
                let alignment = self.read_alignment(&dir, targets)?;
                if options.align_only {
                    return Ok(());
                }
                Input::NonUmls { alignment }
            }
        };

        let mut codes_tx = pool.begin().await?;
        let mut before = None;
        if let Some(replaced) = &todo.replaces {
            before = Some(codes_tx.stats(replaced.id).await?);
            codes_tx.delete_vocabulary(replaced.id).await?;
        }
        let voc_id = match input {
            Input::Umls { release } => {
                let meta_dir = crate::umls::meta_dir(&self.dir.join(UMLS_DIR), release);
                crate::umls::import::import_vocabulary(
                    &mut codes_tx,
                    &meta_dir,
                    todo.vocabulary,
                    release,
                )
                .await?;
                codes_tx
                    .find_vocabulary_id(todo.vocabulary)
                    .await?
                    .context("the imported vocabulary is missing")?
            }
            Input::NonUmls { alignment } => {
                if options.dry_run {
                    codes_tx
                        .ensure_vocabulary_series(&todo.vocabulary.series)
                        .await?;
                }
                let voc_id = codes_tx
                    .create_vocabulary(todo.vocabulary, &todo.origin)
                    .await?;
                alignment.insert(&mut codes_tx, voc_id).await?;
                voc_id
            }
        };
        codes_tx
            .set_vocabulary_positions(&self.latest_first())
            .await?;
        codes_tx.check_vocabulary_invariants(voc_id).await?;
        if !options.dry_run {
            let after = codes_tx.stats(voc_id).await?;
            codes_tx.commit().await?;
            print_stats(todo.vocabulary, "imported", before.as_ref(), &after);
            return Ok(());
        }

        self.set_meaning_changes(&mut codes_tx, todo.vocabulary, voc_id)
            .await?;
        codes_tx.check_meaning_invariants().await?;
        let after = codes_tx.stats(voc_id).await?;
        codes_tx.rollback().await?;
        print_stats(
            todo.vocabulary,
            "dry run, rolled back",
            before.as_ref(),
            &after,
        );
        Ok(())
    }

    async fn set_meaning_changes(
        &self,
        codes_tx: &mut CodesTx,
        vocabulary: &Vocabulary,
        voc_id: VocabularyId,
    ) -> anyhow::Result<()> {
        let codes = self
            .meaning_changes
            .get(vocabulary)
            .map_or(&[][..], Vec::as_slice);
        codes_tx
            .set_meaning_changes(voc_id, codes)
            .await
            .with_context(|| {
                format!(
                    "{}: meaning changes of {vocabulary}",
                    self.dir.join(CHANGED_MEANING_FILE).display()
                )
            })
    }

    /// Sets the meaning changes of every vocabulary in the database
    async fn sync_meaning_changes(&self, pool: &CodesPool) -> anyhow::Result<()> {
        let mut codes_tx = pool.begin().await?;
        for vocabulary in &self.vocabularies {
            let Some(id) = codes_tx.find_vocabulary_id(vocabulary).await? else {
                continue;
            };
            self.set_meaning_changes(&mut codes_tx, vocabulary, id)
                .await?;
        }
        codes_tx.check_meaning_invariants().await?;
        codes_tx.commit().await?;
        Ok(())
    }

    /// Every vocabulary of the database has a row
    async fn check_listed(&self, codes_conn: &mut CodesConn) -> anyhow::Result<()> {
        let database: Vec<Vocabulary> = codes_conn
            .list_vocabularies()
            .await?
            .into_iter()
            .map(|(vocabulary, _)| vocabulary)
            .collect();
        let unlisted = self.unlisted(&database);
        anyhow::ensure!(
            unlisted.is_empty(),
            "in the database but not in {}: {} — add them back",
            self.config_files(),
            unlisted.join(", "),
        );
        Ok(())
    }

    /// The vocabularies of the database without a row, sorted
    fn unlisted(&self, database: &[Vocabulary]) -> Vec<String> {
        let mut unlisted: Vec<String> = database
            .iter()
            .filter(|vocabulary| !self.sources.contains_key(vocabulary))
            .map(Vocabulary::to_string)
            .collect();
        unlisted.sort();
        unlisted
    }

    /// For a vocabulary that is not in the database: the latest version of its
    /// series that is, if it is newer
    fn newer_present<'a>(
        &self,
        vocabulary: &Vocabulary,
        present: &'a BTreeSet<Vocabulary>,
    ) -> Option<&'a Vocabulary> {
        if present.contains(vocabulary) {
            return None;
        }
        let position = self.positions[vocabulary];
        present
            .iter()
            .filter(|v| v.series == vocabulary.series && self.positions[*v] > position)
            .max_by_key(|v| self.positions[*v])
    }

    /// The vocabularies to consider: those named, or all of them.
    fn select(&self, named: &[Vocabulary]) -> anyhow::Result<BTreeSet<Vocabulary>> {
        if named.is_empty() {
            return Ok(self.vocabularies.iter().cloned().collect());
        }
        for vocabulary in named {
            anyhow::ensure!(
                self.sources.contains_key(vocabulary),
                "{vocabulary} is not in {}",
                self.config_files(),
            );
        }
        Ok(named.iter().cloned().collect())
    }

    /// Checks the tables of a non-UMLS vocabulary as they are, without its script
    pub async fn check_tables(
        &self,
        codes_tx: &mut CodesTx,
        vocabulary: &Vocabulary,
    ) -> anyhow::Result<()> {
        let Some(Source::NonUmls { targets, .. }) = self.sources.get(vocabulary) else {
            anyhow::bail!(
                "{vocabulary} is not in {}",
                self.dir.join(NON_UMLS_FILE).display()
            );
        };
        let dir = VocabularyDir::open(&self.dir_of(vocabulary))?;
        self.read_alignment(&dir, targets)?
            .resolve_targets(codes_tx)
            .await?;
        Ok(())
    }

    fn read_alignment(
        &self,
        dir: &VocabularyDir,
        targets: &[Vocabulary],
    ) -> anyhow::Result<Alignment> {
        let alignment = Alignment::read(dir)?;
        alignment
            .check_targets(targets)
            .with_context(|| self.dir.join(NON_UMLS_FILE).display().to_string())?;
        Ok(alignment)
    }
}

fn read_descriptions(path: &Path) -> anyhow::Result<BTreeMap<SeriesName, String>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Row {
        #[serde(rename = "vocabulary")]
        series: SeriesName,
        description: String,
    }
    let mut descriptions = BTreeMap::new();
    let mut reader =
        csv::Reader::from_path(path).with_context(|| format!("cannot read {}", path.display()))?;
    for row in reader.deserialize() {
        let Row {
            series,
            description,
        } = row.with_context(|| format!("error in {}", path.display()))?;
        anyhow::ensure!(
            !description.trim().is_empty(),
            "{}: the description of {series} is empty",
            path.display(),
        );
        anyhow::ensure!(
            !descriptions.contains_key(&series),
            "{}: {series} is listed twice",
            path.display(),
        );
        descriptions.insert(series, description);
    }
    Ok(descriptions)
}

/// The codes in `changed-meaning.csv` by vocabulary, none if there is no such
/// file
/// The rows of a CSV file, each with its file and line
fn read_rows<R: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Vec<(String, R)>> {
    let mut reader =
        csv::Reader::from_path(path).with_context(|| format!("cannot read {}", path.display()))?;
    let headers = reader.headers()?.clone();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.with_context(|| format!("error in {}", path.display()))?;
        let line = record.position().map_or(0, |p| p.line());
        let at = format!("{} line {line}", path.display());
        let row = record.deserialize(Some(&headers)).context(at.clone())?;
        rows.push((at, row));
    }
    Ok(rows)
}

fn read_meaning_changes(
    dir: &Path,
    sources: &HashMap<Vocabulary, Source>,
) -> anyhow::Result<BTreeMap<Vocabulary, Vec<String>>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Row {
        vocabulary: String,
        version: String,
        code: String,
    }
    let path = dir.join(CHANGED_MEANING_FILE);
    let mut changes: BTreeMap<Vocabulary, Vec<String>> = BTreeMap::new();
    if !path.exists() {
        return Ok(changes);
    }
    let mut reader =
        csv::Reader::from_path(&path).with_context(|| format!("cannot read {}", path.display()))?;
    for row in reader.deserialize() {
        let row: Row = row.with_context(|| format!("error in {}", path.display()))?;
        let vocabulary = Vocabulary::new(&row.vocabulary, &row.version);
        anyhow::ensure!(
            sources.contains_key(&vocabulary),
            "{}: {vocabulary} is not in {UMLS_FILE} or {NON_UMLS_FILE}",
            path.display(),
        );
        changes.entry(vocabulary).or_default().push(row.code);
    }
    Ok(changes)
}

/// What the vocabulary records in the database after an import
async fn origin(
    codes_conn: &mut CodesConn,
    source: &Source,
    fingerprints: &BTreeMap<Vocabulary, Option<String>>,
) -> anyhow::Result<VocabularyOrigin> {
    Ok(match source {
        Source::Umls { release } => VocabularyOrigin::Umls {
            version: release.clone(),
        },
        Source::NonUmls {
            revision, targets, ..
        } => VocabularyOrigin::NonUmls {
            revision: *revision,
            targets: targets_with_fingerprints(codes_conn, targets, fingerprints).await?,
        },
    })
}

/// `targets` with the fingerprints they have after the run, as
/// `NAME@VERSION:FINGERPRINT` separated by commas.
async fn targets_with_fingerprints(
    codes_conn: &mut CodesConn,
    targets: &[Vocabulary],
    fingerprints: &BTreeMap<Vocabulary, Option<String>>,
) -> anyhow::Result<String> {
    let mut targets: Vec<&Vocabulary> = targets.iter().collect();
    targets.sort();
    let mut entries = Vec::new();
    for target in targets {
        let fingerprint = match fingerprints.get(target) {
            Some(fingerprint) => fingerprint.clone(),
            None => codes_conn
                .find_vocabulary_origin(target)
                .await?
                .map(|(_, origin)| origin.fingerprint()),
        };
        entries.push(format!("{target}:{}", fingerprint.unwrap_or_default()));
    }
    Ok(entries.join(","))
}

#[derive(Debug, PartialEq, strum::Display)]
#[strum(serialize_all = "lowercase")]
enum Status {
    /// the release has a version that is not configured
    #[strum(serialize = "new version")]
    NewVersion,
    /// the release has a configured version, configured from another release
    #[strum(serialize = "same version")]
    SameVersion,
    /// the release has a configured version, configured from this release
    Configured,
    /// the release has no current version
    Dropped,
}

/// Prints the status of every configured UMLS vocabulary in `release`, and the
/// `umls.csv` rows that would configure the release's versions.
fn print_stats(
    vocabulary: &Vocabulary,
    outcome: &str,
    before: Option<&VocabularyStats>,
    after: &VocabularyStats,
) {
    let before_counts = before.map(counts);
    let mut rows: Vec<(String, Option<i64>, i64)> = Vec::new();
    for (index, (name, value)) in counts(after).into_iter().enumerate() {
        let old = before_counts.as_ref().map(|counts| counts[index].1);
        rows.push((name.to_string(), old, value));
    }
    let mut steps: BTreeMap<String, (Option<i64>, i64)> = BTreeMap::new();
    for step in before.map_or(&[][..], |stats| stats.steps.as_slice()) {
        steps.entry(step_name(step)).or_insert((None, 0)).0 = Some(step.codes);
    }
    for step in &after.steps {
        steps.entry(step_name(step)).or_insert((None, 0)).1 = step.codes;
    }
    let width = rows
        .iter()
        .map(|(name, ..)| name.len())
        .chain(steps.keys().map(|name| name.len() + 2))
        .max()
        .unwrap_or(0);

    println!("\n{vocabulary} ({outcome})");
    println!(
        "  {:<width$} {:>10} {:>10} {:>10}",
        "", "before", "after", "change"
    );
    for (name, old, new) in &rows {
        print_count(name, width, *old, *new);
    }
    println!("  codes with a concept, by import step and relation:");
    for (name, (old, new)) in steps {
        print_count(&format!("  {name}"), width, old.or(before.map(|_| 0)), new);
    }
}

fn counts(stats: &VocabularyStats) -> [(&'static str, i64); 7] {
    [
        ("codes", stats.codes),
        ("terms", stats.terms),
        ("parent-child relations", stats.pc_relations),
        ("roots", stats.roots),
        ("concepts", stats.concepts),
        ("code concepts", stats.code_concepts),
        ("codes without a concept", stats.codes_without_concept),
    ]
}

fn step_name(step: &StepStats) -> String {
    let relation = step
        .relation
        .map_or("no relation".to_string(), |relation| relation.to_string());
    match &step.step {
        Some(name) => format!("{name} ({relation})"),
        None => format!("no step ({relation})"),
    }
}

fn print_count(name: &str, width: usize, before: Option<i64>, after: i64) {
    let (before, change) = match before {
        Some(before) => (before.to_string(), format!("{:+}", after - before)),
        None => ("-".to_string(), "-".to_string()),
    };
    println!("  {name:<width$} {before:>10} {after:>10} {change:>10}");
}

pub fn print_outdated(
    vocabularies: &Vocabularies,
    meta_dir: &Path,
    release: &str,
) -> anyhow::Result<()> {
    let sources = read_current_sources(meta_dir, release)?;
    let mut configured: BTreeMap<&SeriesName, Vec<(&str, &str)>> = BTreeMap::new();
    for (configured_release, vocabulary) in vocabularies.umls() {
        configured
            .entry(&vocabulary.series)
            .or_default()
            .push((&vocabulary.version, configured_release));
    }
    let mut entries = String::new();
    for (series, versions) in &configured {
        let source = sources.get(series.as_str());
        let status = status(versions, source, release);
        let versions = versions
            .iter()
            .map(|(version, configured_release)| format!("{version} ({configured_release})"))
            .collect::<Vec<_>>()
            .join(", ");
        let current = match source {
            Some(source) => format!("{} (since {})", source.version, source.imeta),
            None => "-".into(),
        };
        println!("{series:<16} {versions:<32} {current:<28} {status}");
        if let Some(source) = source
            && status != Status::Configured
        {
            entries += &format!(
                "{series},{},{},{release}\n",
                source.version,
                vocabularies.position_or_next(&Vocabulary::new(series, &source.version)),
            );
        }
    }
    if !entries.is_empty() {
        print!("\n{entries}");
    }
    Ok(())
}

/// `versions` are the configured versions of a vocabulary with their release,
/// `source` its current version in `release`.
fn status(versions: &[(&str, &str)], source: Option<&SourceInfo>, release: &str) -> Status {
    let Some(source) = source else {
        return Status::Dropped;
    };
    match versions
        .iter()
        .find(|(version, _)| *version == source.version)
    {
        None => Status::NewVersion,
        Some((_, configured_release)) if *configured_release == release => Status::Configured,
        Some(_) => Status::SameVersion,
    }
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;

    #[test]
    fn load_vocabularies_config() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vocabularies");
        let vocabularies = Vocabularies::load(&dir).unwrap();
        let mdr: Vec<(&str, String)> = vocabularies
            .umls()
            .filter(|(_, vocabulary)| *vocabulary.series == "MDR")
            .map(|(release, vocabulary)| (release, vocabulary.to_string()))
            .collect();
        assert_eq!(
            mdr,
            [("2024AB", "MDR@27.0".into()), ("2025AB", "MDR@28.0".into())]
        );
    }

    #[test]
    fn unlisted_database_vocabularies() {
        let listed = Vocabulary::new("ICD10", "2019");
        let removed = Vocabulary::new("ICD10", "1998");
        let mut vocabularies = Vocabularies::default();
        vocabularies.sources.insert(
            listed.clone(),
            Source::Umls {
                release: "2025AB".into(),
            },
        );
        assert!(vocabularies.unlisted(from_ref(&listed)).is_empty());
        assert_eq!(vocabularies.unlisted(&[listed, removed]), ["ICD10@1998"]);
    }

    fn vocabularies(positions: &[(&Vocabulary, u32)]) -> Vocabularies {
        Vocabularies {
            vocabularies: positions.iter().map(|(v, _)| (*v).clone()).collect(),
            positions: positions.iter().map(|(v, p)| ((*v).clone(), *p)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn positions_are_dense() {
        let [a, b, c] = ["1998", "2019", "2024"].map(|v| Vocabulary::new("ICD10", v));
        assert!(
            vocabularies(&[(&b, 2), (&a, 1), (&c, 3)])
                .check_positions()
                .is_ok()
        );
        assert!(vocabularies(&[(&a, 1), (&b, 3)]).check_positions().is_err());
        assert!(vocabularies(&[(&a, 1), (&b, 1)]).check_positions().is_err());
        assert!(vocabularies(&[(&a, 0)]).check_positions().is_err());
    }

    #[test]
    fn newer_present_versions() {
        let [v2024, v2019, v1998] = ["2024", "2019", "1998"].map(|v| Vocabulary::new("ICD10", v));
        let mdr = Vocabulary::new("MDR", "28.0");
        let vocabularies = vocabularies(&[(&v2019, 2), (&mdr, 1), (&v1998, 1), (&v2024, 3)]);
        assert_eq!(
            vocabularies.latest_first(),
            [v2024.clone(), v2019.clone(), mdr.clone(), v1998.clone()]
        );
        let present = BTreeSet::from([v2019.clone(), mdr]);
        assert_eq!(vocabularies.newer_present(&v2024, &present), None);
        assert_eq!(vocabularies.newer_present(&v1998, &present), Some(&v2019));
        assert_eq!(vocabularies.newer_present(&v2019, &present), None);
    }

    #[test]
    fn descriptions_of_non_umls_series() {
        let umls = Vocabulary::new("ICD10", "1998");
        let mixed = Vocabulary::new("ICD10", "2019");
        let local = Vocabulary::new("ICPC2B", "2025");
        let check = |described: &[&str]| {
            let mut vocabularies = vocabularies(&[(&umls, 1), (&mixed, 2), (&local, 1)]);
            for vocabulary in [&mixed, &local] {
                let source = Source::NonUmls {
                    revision: 1,
                    targets: vec![],
                };
                vocabularies.sources.insert(vocabulary.clone(), source);
            }
            let source = Source::Umls {
                release: "2025AB".into(),
            };
            vocabularies.sources.insert(umls.clone(), source);
            vocabularies.descriptions = described
                .iter()
                .map(|series| (SeriesName(series.to_string()), "description".into()))
                .collect();
            vocabularies.check_descriptions()
        };
        assert!(check(&["ICPC2B"]).is_ok());
        assert!(check(&[]).is_err());
        assert!(check(&["ICPC2B", "ICD10"]).is_err());
        assert!(check(&["ICPC2B", "RCD2"]).is_err());
    }

    fn source(version: &str) -> SourceInfo {
        SourceInfo {
            version: version.into(),
            imeta: "2024AA".into(),
        }
    }

    #[test]
    fn statuses() {
        let versions = [("27.0", "2024AB"), ("28.0", "2025AB")];
        let status = |s: Option<&SourceInfo>| status(&versions, s, "2026AA");
        assert_eq!(status(Some(&source("29.0"))), Status::NewVersion);
        assert_eq!(status(Some(&source("28.0"))), Status::SameVersion);
        assert_eq!(status(None), Status::Dropped);
        let configured = super::status(&versions, Some(&source("28.0")), "2025AB");
        assert_eq!(configured, Status::Configured);
    }
}
