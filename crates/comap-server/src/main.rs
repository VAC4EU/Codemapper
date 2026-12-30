#![warn(unreachable_pub)]

use anyhow::Context;
use std::{io::IsTerminal, str::FromStr};

use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tower_http::{
    compression::CompressionLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
    trace::TraceLayer,
};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

const DEFAULT_RUST_LOG: &str = "comap=debug,tower_http::trace=debug,info";

#[derive(serde::Deserialize)]
struct Config {
    app_database_url: String,
    codes_database_url: String,
    #[serde(default = "default_bind")]
    bind: String,
    /// Base path prepended to API paths in the OpenAPI spec (e.g. behind a reverse proxy).
    api_base_url: String,
    worker_threads: Option<usize>,
    /// Per pool
    max_connections: Option<u32>,
    /// Postgres `statement_timeout`, e.g. `30s`
    statement_timeout: Option<String>,
    #[serde(flatten)]
    server: comap_server::Config,
}

fn default_bind() -> String {
    "0.0.0.0:3000".into()
}

async fn connect(url: &str, config: &Config, read_only: bool) -> anyhow::Result<PgPool> {
    let mut pool_options = PgPoolOptions::new();
    if let Some(max) = config.max_connections {
        pool_options = pool_options.max_connections(max);
    }
    let mut connect_options = PgConnectOptions::from_str(url)?;
    if let Some(timeout) = &config.statement_timeout {
        connect_options = connect_options.options([("statement_timeout", timeout)]);
    }
    if read_only {
        connect_options = connect_options.options([("default_transaction_read_only", "on")]);
    }
    Ok(pool_options.connect_with(connect_options).await?)
}

fn init_logging() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_RUST_LOG));
    // systemd sets JOURNAL_STREAM when stdout/stderr are connected to the journal
    let journald = match std::env::var_os("JOURNAL_STREAM") {
        Some(_) => tracing_journald::layer().ok(),
        None => None,
    };
    let fmt = match journald {
        Some(_) => None,
        None => {
            Some(tracing_subscriber::fmt::layer().with_ansi(std::io::stdout().is_terminal()))
        }
    };
    tracing_subscriber::registry()
        .with(filter)
        .with(journald)
        .with(fmt)
        .init();
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config_path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "comap-server.toml".into());
    let config: Config = toml::from_str(
        &std::fs::read_to_string(&config_path)
            .with_context(|| format!("read config from {config_path}"))?,
    )
    .context("error in config file")?;

    if std::env::var_os("RUST_LIB_BACKTRACE").is_none() {
        // SAFETY: no other threads yet
        unsafe { std::env::set_var("RUST_LIB_BACKTRACE", "1") };
    }

    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.enable_all();
    if let Some(worker_threads) = config.worker_threads {
        runtime.worker_threads(worker_threads);
    }
    runtime.build()?.block_on(serve(config))
}

async fn serve(config: Config) -> anyhow::Result<()> {
    init_logging();

    let codes_pool =
        comap_codes::CodesPool::new(connect(&config.codes_database_url, &config, true).await?);
    let app_pool = connect(&config.app_database_url, &config, false).await?;

    let app = comap_server::router(
        codes_pool,
        app_pool.clone(),
        app_pool,
        config.server,
        config.api_base_url,
    )
    .await?
    .layer(CompressionLayer::new())
    // Responses carry the id in `x-request-id`
    .layer(PropagateRequestIdLayer::x_request_id())
    .layer(
        TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<_>| {
            let request_id = request
                .extensions()
                .get::<RequestId>()
                .and_then(|id| id.header_value().to_str().ok())
                .unwrap_or_default();
            tracing::debug_span!(
                "request",
                request_id,
                method = %request.method(),
                uri = %request.uri(),
                user = tracing::field::Empty,
            )
        }),
    )
    .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid));

    let listener = tokio::net::TcpListener::bind(&config.bind).await?;
    tracing::info!("listening on {}", config.bind);
    axum::serve(listener, app).await?;
    Ok(())
}
