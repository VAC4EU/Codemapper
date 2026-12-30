use clap::Subcommand;

use crate::{CodesPool, Vocabulary, ask, util};

#[derive(Subcommand)]
pub enum Command {
    Delete {
        /// Skip the confirmation prompt
        #[clap(long)]
        yes: bool,
    },
    Summary,
    PrintCodesCsv,
    PrintRelationsCsv,
    PrintTermsCsv,
}

impl Command {
    pub async fn dispatch(self, vocabulary: Vocabulary, pool: CodesPool) -> anyhow::Result<()> {
        let mut codes_tx = pool.begin().await?;
        match self {
            Self::Delete { yes } => {
                if !yes {
                    let answer = ask("which vocabulary? ")?;
                    anyhow::ensure!(answer.trim() == vocabulary.to_string(), "wrong answer");
                }
                let voc_id = codes_tx.get_vocabulary_id(&vocabulary).await?;
                codes_tx.delete_vocabulary(voc_id).await?;
            }
            Self::Summary => {
                let voc_id = codes_tx.get_vocabulary_id(&vocabulary).await?;
                let summary = codes_tx.summary(voc_id).await?;
                println!("Codes:        {}", summary.codes);
                println!("Relations:    {}", summary.relations);
                println!("PC relations: {}", summary.pc_relations);
                println!("Roots ({}):", summary.roots.len());
                for root in &summary.roots {
                    println!("  {root}");
                }
            }
            Self::PrintCodesCsv => {
                let voc_id = codes_tx.get_vocabulary_id(&vocabulary).await?;
                print!("{}", util::to_csv(&codes_tx.codes(voc_id).await?)?);
            }
            Self::PrintRelationsCsv => {
                let voc_id = codes_tx.get_vocabulary_id(&vocabulary).await?;
                let mut wtr = csv::Writer::from_writer(std::io::stdout());
                wtr.write_record(["type", "code1", "code2"])?;
                for row in &codes_tx.relations(voc_id).await? {
                    wtr.write_record([&row.r#type, &row.code1, &row.code2])?;
                }
                wtr.flush()?;
            }
            Self::PrintTermsCsv => {
                let voc_id = codes_tx.get_vocabulary_id(&vocabulary).await?;
                print!("{}", util::to_csv(&codes_tx.terms(voc_id).await?)?);
            }
        }
        codes_tx.commit().await?;
        Ok(())
    }
}
