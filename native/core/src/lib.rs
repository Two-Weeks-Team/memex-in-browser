use rusqlite::Connection;
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const SCHEMA_VERSION: u32 = 8;
pub type StoreResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

/// Open the M2a encrypted store with its existing raw 32-byte Keychain key.
/// New installations start with the current native schema.
pub fn open_memory(path: &Path, key: &[u8; 32]) -> StoreResult<Connection> {
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }

    let mut connection = Connection::open(path)?;
    apply_key(&connection, key)?;
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !matches!(version, 0 | 6..=SCHEMA_VERSION) {
        return Err(format!("unsupported memory schema version {version}").into());
    }

    connection.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         PRAGMA temp_store=MEMORY;
         PRAGMA secure_delete=ON;",
    )?;
    let backup = path.with_extension("sqlite3.migration");
    let staging = path.with_extension("sqlite3.migration-copy");
    match fs::remove_file(&staging) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if matches!(version, 6..SCHEMA_VERSION) && !backup.exists() {
        let busy: i64 =
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy != 0 {
            return Err("could not checkpoint the encrypted database before migration".into());
        }
        let mut temporary = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&staging)?;
        io::copy(&mut fs::File::open(path)?, &mut temporary)?;
        temporary.sync_all()?;
        fs::rename(&staging, &backup)?;
    }
    if version < SCHEMA_VERSION {
        let migration = connection.transaction()?;
        if version == 0 {
            migration.execute_batch(include_str!("schema_v6.sql"))?;
        }
        if version < 7 {
            migration.execute_batch(include_str!("schema_v7.sql"))?;
        }
        migration.execute_batch(include_str!("schema_v8.sql"))?;
        migration.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        migration.commit()?;
    }
    import_legacy_speech(
        &mut connection,
        &path.with_file_name("memex-in-browser.sqlite3"),
    )?;
    if backup.exists() {
        let mut statement = connection.prepare("PRAGMA quick_check")?;
        let results = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if results != ["ok"] {
            return Err("post-migration memory integrity check failed".into());
        }
        fs::remove_file(backup)?;
    }
    Ok(connection)
}

fn import_legacy_speech(connection: &mut Connection, path: &Path) -> StoreResult<()> {
    let complete: bool =
        connection.query_row("SELECT EXISTS(SELECT 1 FROM legacy_import)", [], |row| {
            row.get(0)
        })?;
    if complete {
        return Ok(());
    }
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err("legacy speech database is not a file".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            connection.execute("INSERT INTO legacy_import VALUES (1)", [])?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    }
    let canonical = fs::canonicalize(path)?;
    let mut uri =
        url::Url::from_file_path(canonical).map_err(|()| "invalid legacy database path")?;
    uri.set_query(Some("mode=ro"));
    connection.execute("ATTACH DATABASE ?1 AS m1 KEY ''", [uri.as_str()])?;
    let result = (|| -> StoreResult<()> {
        let transaction = connection.transaction()?;
        let version: u32 = transaction.query_row("PRAGMA m1.user_version", [], |row| row.get(0))?;
        if version != 1 {
            return Err("unsupported legacy speech database".into());
        }
        transaction.execute_batch(
            "INSERT INTO main.profiles(profile_id,name,device_id,first_seen,last_seen)
             SELECT profile_id,name,device_id,first_seen,last_seen FROM m1.profiles;
             INSERT INTO main.utterance_log(
                 id,ts,device_id,profile_id,page_key,rule,evidence_ids,evidence_key,outcome,reason,text,links,shown_at
             ) SELECT id,ts,device_id,profile_id,page_key,rule,evidence_ids,evidence_key,outcome,reason,text,links,shown_at
               FROM m1.utterance_log;
             INSERT INTO main.legacy_import VALUES(1);",
        )?;
        transaction.commit()?;
        Ok(())
    })();
    let detached = connection.execute("DETACH DATABASE m1", []);
    result?;
    detached?;
    Ok(())
}

pub mod store;

pub mod wire;

pub mod mcp;

pub mod validation;

pub mod validation_runner;

pub mod access;

pub mod embedding;

fn apply_key(connection: &Connection, key: &[u8; 32]) -> rusqlite::Result<()> {
    let encoded = key
        .iter()
        .fold(String::with_capacity(64), |mut output, byte| {
            write!(output, "{byte:02x}").expect("writing to a String cannot fail");
            output
        });
    connection.execute_batch(&format!("PRAGMA key = \"x'{encoded}'\";"))?;
    Ok(())
}

pub mod capture;

pub mod feed;

pub mod topics;

pub mod wiki;

pub mod soul;

pub mod speech;
