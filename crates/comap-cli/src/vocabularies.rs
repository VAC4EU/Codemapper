use std::path::PathBuf;

use anyhow::Context as _;
use clap::Subcommand;

use crate::{CodesPool, Vocabulary, import};

#[derive(Subcommand)]
pub enum Command {
    List {
        #[clap(long = "vocabulary", value_name = "VOCABULARY")]
        series: Option<String>,
    },
    /// Write the descriptions of the non-UMLS series in
    /// non-umls/series.csv to the database
    WriteDescriptions {
        /// Directory holding umls.csv, non-umls.csv and non-umls/
        #[clap(long, default_value = "vocabularies")]
        dir: PathBuf,
    },
    /// Check the tables of non-UMLS vocabularies, without running their scripts.
    /// Their targets must be in the database
    CheckTables {
        #[clap(required = true)]
        vocabularies: Vec<Vocabulary>,
        /// Directory holding umls.csv, non-umls.csv and non-umls/
        #[clap(long, default_value = "vocabularies")]
        dir: PathBuf,
    },
    /// Check the invariants of the codes database for each vocabulary, or
    /// those given
    Check {
        #[clap(long = "vocabulary", value_name = "VOCABULARY")]
        vocabularies: Vec<Vocabulary>,
    },
}

impl Command {
    pub async fn dispatch(self, pool: CodesPool) -> anyhow::Result<()> {
        let mut codes_conn = pool.acquire().await?;
        match self {
            Self::List { series: only } => {
                let mut found = false;
                for series in codes_conn.list_series().await? {
                    if only.as_ref().is_some_and(|only| *only != *series) {
                        continue;
                    }
                    found = true;
                    for info in codes_conn.list_series_versions(&series).await? {
                        println!("{series}@{}: {}", info.version, info.origin);
                    }
                }
                anyhow::ensure!(only.is_none() || found, "series not found");
            }
            Self::WriteDescriptions { dir } => {
                let vocabularies = import::Vocabularies::load(&dir)?;
                let mut codes_tx = pool.begin().await?;
                let written = vocabularies.write_descriptions(&mut codes_tx).await?;
                codes_tx.commit().await?;
                for series in written {
                    println!("{series}");
                }
            }
            Self::CheckTables { vocabularies, dir } => {
                let config = import::Vocabularies::load(&dir)?;
                let mut codes_tx = pool.begin().await?;
                for vocabulary in &vocabularies {
                    config
                        .check_tables(&mut codes_tx, vocabulary)
                        .await
                        .with_context(|| format!("tables of {vocabulary}"))?;
                    println!("{vocabulary}: ok");
                }
                codes_tx.rollback().await?;
            }
            Self::Check { vocabularies } => {
                let vocabularies = if vocabularies.is_empty() {
                    codes_conn.list_vocabulary_names().await?
                } else {
                    vocabularies
                };
                let mut broken = 0;
                for vocabulary in &vocabularies {
                    let voc_id = codes_conn
                        .find_vocabulary_id(vocabulary)
                        .await?
                        .with_context(|| format!("unknown vocabulary {vocabulary}"))?;
                    if let Err(e) = codes_conn.check_vocabulary_invariants(voc_id).await {
                        broken += 1;
                        println!("{vocabulary}: {e:#}");
                    } else {
                        println!("{vocabulary}: ok");
                    }
                }
                if let Err(e) = codes_conn.check_meaning_invariants().await {
                    broken += 1;
                    println!("meaning changes: {e:#}");
                }
                anyhow::ensure!(broken == 0, "{broken} checks failed");
            }
        }
        Ok(())
    }
}
