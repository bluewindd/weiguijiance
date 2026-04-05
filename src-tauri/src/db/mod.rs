pub mod queries;
pub mod schema;

use anyhow::Result;
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use chrono::Local;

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
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base.join("violation-detector");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn init_database() -> Result<(Connection, PathBuf)> {
    let db_path = app_data_dir()?.join("violation_detector.db");

    match open_and_prepare_db(&db_path) {
        Ok(conn) => Ok((conn, db_path)),
        Err(first_err) => {
            let backup_path = db_path.with_extension(format!(
                "broken.{}.db",
                Local::now().format("%Y%m%d_%H%M%S")
            ));
            let _ = fs::rename(&db_path, &backup_path);
            let _ = fs::remove_file(&db_path);
            let conn = open_and_prepare_db(&db_path).map_err(|second_err| {
                anyhow::anyhow!(
                    "init database failed. first_err={}, second_err={}, backup={}",
                    first_err,
                    second_err,
                    backup_path.display()
                )
            })?;
            Ok((conn, db_path))
        }
    }
}

fn open_and_prepare_db(db_path: &PathBuf) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    schema::apply_pragmas(&conn)?;
    schema::create_tables(&conn)?;
    Ok(conn)
}
