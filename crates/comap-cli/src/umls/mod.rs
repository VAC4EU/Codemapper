use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::Subcommand;

use crate::{CodesPool, Vocabulary, ask};

pub mod import;
pub mod read;
mod tty_classes;
pub use comap_codes::umls::{CodeInfo, RelUmls, Suppress, Term, UmlsData};
pub use tty_classes::read_tty_classes;

/// The META directory of a release below the directory holding the releases.
pub fn meta_dir(base: &Path, version: &str) -> PathBuf {
    base.join(format!("{version}/{version}-full/{version}/META"))
}

#[derive(clap::Args)]
pub struct Args {
    /// UMLS release version (e.g. 2025AB); the META directory is derived
    /// from it as <BASE>/{version}/{version}-full/{version}/META
    #[clap(long)]
    version: String,
    /// Directory holding the UMLS release directories
    #[clap(long, default_value = "vocabularies/umls")]
    base: PathBuf,
    #[command(subcommand)]
    command: Command,
}

impl Args {
    pub async fn dispatch(self, pool: CodesPool) -> anyhow::Result<()> {
        self.command.dispatch(&self.base, &self.version, pool).await
    }
}

#[derive(Subcommand)]
pub enum Command {
    /// Show the current version of a vocabulary in the UMLS META directory
    ShowVocabulary {
        /// Source abbreviation (e.g. ICD10CM)
        #[clap(long)]
        sab: String,
    },
    /// Compare the vocabularies of umls.csv with the current
    /// versions in the UMLS META directory
    Outdated {
        /// Directory holding umls.csv
        #[clap(long, default_value = "vocabularies")]
        dir: PathBuf,
    },
    /// Import a vocabulary from the UMLS META directory into the comap database
    Import {
        /// Vocabulary to import as `NAME@VERSION` (e.g. ICD10CM@2026); the UMLS META
        /// directory must provide exactly this version
        #[clap(long)]
        vocabulary: Vocabulary,
        /// Skip confirmation prompt
        #[clap(long)]
        yes: bool,
    },
}

impl Command {
    async fn dispatch(
        self,
        base: &Path,
        umls_version: &str,
        pool: CodesPool,
    ) -> anyhow::Result<()> {
        let meta_dir = meta_dir(base, umls_version);
        match self {
            Self::ShowVocabulary { sab } => {
                let info = read::read_vocabulary_info(&meta_dir, umls_version, &sab)?;
                println!("{}@{}: {}", sab, info.version, info.description);
            }
            Self::Outdated { dir } => {
                let vocabularies = crate::import::Vocabularies::load(&dir)?;
                crate::import::print_outdated(&vocabularies, &meta_dir, umls_version)?;
            }
            Self::Import { vocabulary, yes } => {
                let mut codes_tx = pool.begin().await?;
                if !import::import_vocabulary(&mut codes_tx, &meta_dir, &vocabulary, umls_version)
                    .await?
                {
                    return Ok(());
                }
                let voc_id = codes_tx
                    .find_vocabulary_id(&vocabulary)
                    .await?
                    .context("the imported vocabulary is missing")?;
                codes_tx.check_vocabulary_invariants(voc_id).await?;
                if !yes {
                    let answer = ask("Confirm? (y/N) ")?;
                    anyhow::ensure!(answer.trim() == "y", "not confirmed");
                }
                codes_tx.commit().await?;
            }
        }
        Ok(())
    }
}
