use anyhow::Context as _;
use clap::Subcommand;
use comap_app::db::AppPool;

use crate::CodesPool;

#[derive(Subcommand)]
pub enum Command {
    /// Migrate the codes and the app database, or only those selected
    Migrate {
        /// Migrate the codes database
        #[clap(long)]
        codes: bool,
        /// Migrate the app database
        #[clap(long)]
        app: bool,
        #[clap(long, env = "APP_DATABASE_URL", hide_env_values = true)]
        app_database_url: Option<String>,
    },
}

impl Command {
    pub async fn dispatch(self, pool: CodesPool) -> anyhow::Result<()> {
        match self {
            Self::Migrate {
                codes,
                app,
                app_database_url,
            } => {
                if codes {
                    pool.migrate().await?;
                }
                if app {
                    let url = app_database_url
                        .context("--app-database-url or APP_DATABASE_URL is required")?;
                    let app_pool = AppPool::connect(&url).await?;
                    app_pool.migrate().await?;
                }
            }
        }
        Ok(())
    }
}
