use sqlx::{PgPool, Postgres, Transaction};

/// Wraps the pool for comap's own database (auth, projects, mappings,
/// reviews), so it can't be confused with the codes/UMLS pool at a call site.
/// Read operations are methods on this type; writes go through [`AppTx`].
#[derive(Clone)]
pub struct AppPool(pub(super) PgPool);

impl AppPool {
    pub fn new(pool: PgPool) -> Self {
        Self(pool)
    }

    pub async fn connect(url: &str) -> sqlx::Result<Self> {
        Ok(Self(PgPool::connect(url).await?))
    }

    pub async fn migrate(&self) -> Result<(), sqlx::migrate::MigrateError> {
        sqlx::migrate!().run(&self.0).await
    }

    /// Begin a transaction for one or more write operations. The writes are
    /// methods on the returned [`AppTx`] and are persisted by [`AppTx::commit`].
    pub async fn begin(&self) -> sqlx::Result<AppTx> {
        Ok(AppTx(self.0.begin().await?))
    }
}

/// Captures a transaction on the app database. Every write operation is a
/// method here, so a handler can group related writes into one atomic unit and
/// commit them together (or drop this to roll back).
pub struct AppTx(pub(super) Transaction<'static, Postgres>);

impl AppTx {
    pub async fn commit(self) -> sqlx::Result<()> {
        self.0.commit().await
    }
}
