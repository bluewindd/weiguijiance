pub mod queries;
pub mod schema;

use anyhow::Result;
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct DbState {
    pub conn: Arc<Mutex<Connection>>,
}

impl DbState {
    pub fn new(conn: Connection) -> Self {
        Self {
            conn: Arc::new(Mutex::new(conn)),
        }
    }
}

pub fn app_data_dir() -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .map_err(|_| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
    let dir = base.join("violation-detector");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn init_database() -> Result<(Connection, PathBuf)> {
    let db_path = app_data_dir()?.join("violation_detector.db");
    let conn = Connection::open(&db_path)?;
    schema::apply_pragmas(&conn)?;
    schema::create_tables(&conn)?;
    Ok((conn, db_path))
}
