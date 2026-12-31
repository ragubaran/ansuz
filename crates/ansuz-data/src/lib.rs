//! Data layer (`ansuz-data`): `SeaORM` behind one door.
//!
//! A [`Db`] can only be obtained through [`connect_and_migrate`], so a connection whose
//! migrations have not run does not exist. The same entities work on SQLite (offline desktop)
//! and Postgres (server); the URL scheme picks the backend, the crate features pick which
//! drivers are compiled in.
//!
//! `deny.toml` lists the crates allowed to depend on `sea-orm`, so a UI or terminal crate
//! cannot reach the database driver directly.

#![allow(
    clippy::disallowed_types,
    reason = "ansuz-data is the one place allowed to name the raw connection type"
)]

pub use sea_orm::DbErr;
use sea_orm::{Database, DatabaseConnection};
pub use sea_orm_migration::MigratorTrait;

/// A migrated database connection. Query through [`Db::conn`] with `SeaORM` entities.
#[derive(Debug, Clone)]
pub struct Db(DatabaseConnection);

impl Db {
    /// Returns the underlying connection to pass to `SeaORM` entity queries.
    #[must_use]
    pub const fn conn(&self) -> &DatabaseConnection {
        &self.0
    }
}

/// Connects to `url` (`sqlite://app.db?mode=rwc`, `postgres://...`) and applies every pending
/// migration of `M` before returning.
///
/// # Errors
///
/// Returns [`DbErr`] if the connection fails or any migration fails; the failed migration is
/// named in the error.
pub async fn connect_and_migrate<M: MigratorTrait>(url: &str) -> Result<Db, DbErr> {
    let conn = Database::connect(url).await?;
    M::up(&conn, None).await?;
    Ok(Db(conn))
}

#[cfg(test)]
mod tests {
    use sea_orm_migration::{async_trait, prelude::*};

    use super::*;

    #[derive(DeriveMigrationName)]
    struct CreateNote;

    #[async_trait::async_trait]
    impl MigrationTrait for CreateNote {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            let note = Table::create()
                .table("note")
                .col(ColumnDef::new("id").integer().not_null().primary_key())
                .to_owned();
            manager.create_table(note).await
        }
    }

    struct Good;

    impl MigratorTrait for Good {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(CreateNote)]
        }
    }

    #[derive(DeriveMigrationName)]
    struct NotSql;

    #[async_trait::async_trait]
    impl MigrationTrait for NotSql {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            manager
                .get_connection()
                .execute_unprepared("NOT SQL")
                .await
                .map(|_| ())
        }
    }

    struct Broken;

    impl MigratorTrait for Broken {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            vec![Box::new(NotSql)]
        }
    }

    #[tokio::test]
    async fn db_comes_back_with_migrations_applied() -> Result<(), DbErr> {
        let db = connect_and_migrate::<Good>("sqlite::memory:").await?;
        assert_eq!(Good::get_applied_migrations(db.conn()).await?.len(), 1);
        Ok(())
    }

    /// Runs only with `--features postgres` and `ANSUZ_TEST_POSTGRES_URL` pointing at a server.
    #[cfg(feature = "postgres")]
    #[tokio::test]
    async fn postgres_applies_migrations_when_a_server_is_configured() -> Result<(), DbErr> {
        let Ok(url) = std::env::var("ANSUZ_TEST_POSTGRES_URL") else {
            return Ok(());
        };
        let db = connect_and_migrate::<Good>(&url).await?;
        assert_eq!(Good::get_applied_migrations(db.conn()).await?.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn failed_migration_returns_error_not_a_db() {
        assert!(
            connect_and_migrate::<Broken>("sqlite::memory:")
                .await
                .is_err()
        );
    }
}
