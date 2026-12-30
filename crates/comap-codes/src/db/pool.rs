use std::ops::DerefMut;

use sqlx::{PgConnection, PgPool, Postgres, Transaction, pool::PoolConnection};

/// Wraps the pool for the codes database, so it can't be confused with the
/// app pool at a call site
#[derive(Clone)]
pub struct CodesPool(pub(crate) PgPool);

impl CodesPool {
    pub fn new(pool: PgPool) -> Self {
        Self(pool)
    }

    pub async fn connect(url: &str) -> sqlx::Result<Self> {
        Ok(Self(PgPool::connect(url).await?))
    }

    pub async fn acquire(&self) -> sqlx::Result<CodesConn> {
        Ok(Codes(self.0.acquire().await?))
    }

    pub async fn begin(&self) -> sqlx::Result<CodesTx> {
        Ok(Codes(self.0.begin().await?))
    }

    pub async fn migrate(&self) -> Result<(), sqlx::migrate::MigrateError> {
        sqlx::migrate!().run(&self.0).await
    }
}

/// The reads are methods of every `Codes<C>`, the writes only of [`CodesTx`]
pub struct Codes<C>(C);

pub type CodesConn = Codes<PoolConnection<Postgres>>;

pub type CodesTx = Codes<Transaction<'static, Postgres>>;

impl<C: DerefMut<Target = PgConnection>> Codes<C> {
    pub(crate) fn connection(&mut self) -> &mut PgConnection {
        &mut self.0
    }
}

impl CodesTx {
    pub async fn commit(self) -> sqlx::Result<()> {
        self.0.commit().await
    }

    pub async fn rollback(self) -> sqlx::Result<()> {
        self.0.rollback().await
    }
}
