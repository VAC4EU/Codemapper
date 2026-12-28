use clap::{Parser, Subcommand};
use comap_app::db::AppPool;
use tracing_subscriber::EnvFilter;

use comap_cli::{
    CodesPool, Vocabulary, database, import, mappings, umls, vocabularies, vocabulary,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init();
    Args::parse().dispatch().await
}

fn init() {
    dotenvy::dotenv().ok();
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("comap=DEBUG"));
    tracing_subscriber::fmt()
        .without_time()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();
}

#[derive(Parser)]
struct Args {
    /// Comap database URL
    #[clap(long, env = "COMAP_DATABASE_URL", hide_env_values = true)]
    comap_database_url: String,
    #[command(subcommand)]
    command: Command,
}

impl Args {
    async fn dispatch(self) -> anyhow::Result<()> {
        let pool = CodesPool::connect(&self.comap_database_url).await?;
        self.command.dispatch(pool, self.comap_database_url).await
    }
}

#[derive(Subcommand)]
enum Command {
    Vocabularies {
        #[command(subcommand)]
        command: vocabularies::Command,
    },
    Vocabulary {
        vocabulary: Vocabulary,
        #[command(subcommand)]
        command: vocabulary::Command,
    },
    Database {
        #[command(subcommand)]
        command: database::Command,
    },
    Mappings {
        #[clap(long, env = "APP_DATABASE_URL", hide_env_values = true)]
        app_database_url: String,
        #[command(subcommand)]
        command: mappings::Command,
    },
    Import(import::Args),
    Umls(umls::Args),
}

impl Command {
    async fn dispatch(self, pool: CodesPool, database_url: String) -> anyhow::Result<()> {
        match self {
            Self::Database { command } => command.dispatch(pool).await,
            Self::Mappings {
                app_database_url,
                command,
            } => {
                let app_pool = AppPool::connect(&app_database_url).await?;
                command.dispatch(&app_pool, &pool).await
            }
            Self::Vocabularies { command } => command.dispatch(pool).await,
            Self::Vocabulary {
                vocabulary,
                command,
            } => command.dispatch(vocabulary, pool).await,
            Self::Umls(args) => args.dispatch(pool).await,
            Self::Import(args) => args.dispatch(pool, database_url).await,
        }
    }
}
