#![forbid(unsafe_code)]

mod ai;
mod crypto;
mod db;
mod language;
mod resources;
mod thread_tokens;
mod views;
mod web;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use auth_mini_axum::{AuthMiniLayer, JwksCachePolicy};
use db::Database;
use thiserror::Error;
use views::ViewCounter;

pub use web::router;

/// Auth Mini audience this service verifies. It is a stable token identity,
/// not the public hostname: the Docs rename keeps the pre-rename audience so
/// credentials issued while the product was called CTX stay valid.
pub const AUTH_AUDIENCE: &str = "ctx.ntnl.io";

#[derive(Clone, Debug)]
pub struct App {
    database: Database,
    views: Arc<ViewCounter>,
}

#[derive(Debug, Error)]
pub enum HttpServerError {
    #[error("failed to prepare the Docs data directory")]
    DataDirectory(#[source] std::io::Error),
    #[error("failed to initialize the Docs database")]
    Database(#[from] db::DatabaseError),
    #[error("failed to initialize Auth Mini verification")]
    Auth(#[from] auth_mini_axum::AuthMiniError),
    #[error("HTTP server I/O error")]
    Io(#[from] std::io::Error),
}

impl App {
    /// Opens Docs's host-local state directory and `SQLite` database.
    ///
    /// # Errors
    ///
    /// Returns an error when the state directory or database cannot be prepared.
    pub fn from_home() -> Result<Self, HttpServerError> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let state_directory = home.join(".ctx");
        std::fs::create_dir_all(&state_directory).map_err(HttpServerError::DataDirectory)?;
        Ok(Self {
            database: Database::open(state_directory)?,
            views: Arc::new(ViewCounter::new()),
        })
    }

    /// Starts Docs's authenticated HTTP server at the supplied local address.
    ///
    /// # Errors
    ///
    /// Returns an error when Auth Mini setup, listener binding, or serving fails.
    pub async fn serve(self, address: SocketAddr) -> Result<(), HttpServerError> {
        let auth = AuthMiniLayer::from_issuer_background(
            "https://auth.ntnl.io",
            AUTH_AUDIENCE,
            JwksCachePolicy::default(),
        )?;
        let worker_database = self.database.clone();
        tokio::spawn(async move {
            ai::run_worker(worker_database).await;
        });
        let view_database = self.database.clone();
        let counter = Arc::clone(&self.views);
        tokio::spawn(async move {
            views::run_flusher(view_database, counter).await;
        });
        let app = web::router(self.database, self.views, &auth);
        let listener = tokio::net::TcpListener::bind(address).await?;
        axum::serve(listener, app).await?;
        Ok(())
    }
}
