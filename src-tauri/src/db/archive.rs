use super::{Connection, Database};
use rusqlite::{backup::Backup, OpenFlags, MAIN_DB};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempDir};
use walkdir::WalkDir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const PENDING: &str = "restore-pending";
const DATABASE: &str = "vault.db";
const MAX_ENTRIES: usize = 25_000;
const MAX_DATABASE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_IMAGE: u64 = 64 * 1024 * 1024;
const MAX_ARCHIVE: u64 = 8 * 1024 * 1024 * 1024;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) fn vault_directory() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(|value| PathBuf::from(value).join("GameVault"))
        .ok_or_else(|| "LOCALAPPDATA is missing.".into())
}

pub(crate) fn export(database: &Database, directory: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().ok_or("Select a backup destination.")?;
    if !destination.is_absolute()
        || !destination
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err("Select a ZIP backup file.".into());
    }
    let snapshot = NamedTempFile::new_in(directory)?;
    {
        let connection = database.connection()?;
        let (busy, _, _): (i64, i64, i64) =
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        if busy != 0 {
            return Err("The library is busy. Try exporting again.".into());
        }
        connection.backup(MAIN_DB, snapshot.path(), None)?;
    }
    {
        let copy = Connection::open(snapshot.path())?;
        copy.execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA secure_delete=ON;
            DELETE FROM settings WHERE key IN ('steam_api_key','rawg_api_key','gdrive_client_secret','gdrive_refresh_token'); VACUUM;",
        )?;
    }
    let mut temporary = NamedTempFile::new_in(parent)?;
    {
        let mut zip = ZipWriter::new(temporary.as_file_mut());
        let compressed = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(true);
        zip.start_file(DATABASE, compressed)?;
        let mut total = copy_entry(snapshot.path(), &mut zip, MAX_DATABASE)?;
        let mut entries = 1;
        for kind in ["artwork", "achievements"] {
            let root = directory.join("cache").join(kind);
            if !root.is_dir() {
                continue;
            }
            for entry in WalkDir::new(&root).min_depth(1).follow_links(false) {
                let entry = entry?;
                if !entry.file_type().is_file() {
                    continue;
                }
                let relative = entry
                    .path()
                    .strip_prefix(&root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let name = format!("cache/{kind}/{relative}");
                if image_entry(&name).is_none() {
                    continue;
                }
                zip.start_file(name, SimpleFileOptions::default())?;
                entries += 1;
                if entries > MAX_ENTRIES {
                    return Err("The backup archive is too large.".into());
                }
                total += copy_entry(entry.path(), &mut zip, MAX_IMAGE.min(MAX_ARCHIVE - total))?;
            }
        }
        zip.finish()?;
    }
    temporary.as_file().sync_all()?;
    temporary.persist(destination)?;
    Ok(())
}

fn copy_entry(path: &Path, output: &mut impl io::Write, limit: u64) -> Result<u64> {
    let count = io::copy(&mut File::open(path)?.take(limit + 1), output)?;
    if count > limit {
        return Err("The backup archive is too large.".into());
    }
    Ok(count)
}

pub(crate) fn stage(directory: &Path, source: &Path) -> Result<()> {
    let mut archive = ZipArchive::new(File::open(source)?)?;
    if archive.len() > MAX_ENTRIES {
        return Err("The backup archive is too large.".into());
    }
    let stage = TempDir::new_in(directory)?;
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() || entry.is_symlink() {
            continue;
        }
        let name = entry.name();
        let cap = if name == DATABASE {
            MAX_DATABASE
        } else if image_entry(name).is_some() {
            MAX_IMAGE
        } else {
            continue;
        };
        let path = stage.path().join(name);
        let declared = entry.size();
        total = total.saturating_add(declared);
        if declared > cap || total > MAX_ARCHIVE {
            return Err("The backup archive is too large.".into());
        }
        fs::create_dir_all(path.parent().ok_or("Invalid backup entry.")?)?;
        let mut file = File::options().create_new(true).write(true).open(path)?;
        if io::copy(&mut (&mut entry).take(declared + 1), &mut file)? != declared {
            return Err("The backup archive contains a damaged file.".into());
        }
    }
    let file = stage.path().join(DATABASE);
    if !file.is_file() {
        return Err("The backup does not contain vault.db.".into());
    }
    {
        let connection = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        validate(&connection)?;
    }
    // Validate migrations before scheduling the restart. The live library is untouched.
    drop(Database::open_file(&file)?);
    fs::rename(stage.path(), directory.join(PENDING))?;
    Ok(())
}

pub(crate) fn cancel(directory: &Path) {
    let pending = directory.join(PENDING);
    if fs::symlink_metadata(&pending).is_ok_and(|entry| entry.is_dir() && !entry.is_symlink()) {
        let _ = fs::remove_dir_all(pending);
    }
}

pub(crate) fn restore(database: &Database, directory: &Path) -> Result<bool> {
    let stage = directory.join(PENDING);
    if !stage.is_dir() {
        return Ok(false);
    }
    let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let file = stage.join(DATABASE);
    let mut incoming = Connection::open(&file)?;
    validate(&incoming)?;
    {
        let transaction = incoming.transaction()?;
        for (table, column, kind) in [
            ("games", "cover_path", "artwork"),
            ("games", "banner_path", "artwork"),
            ("achievements", "icon_path", "achievements"),
            ("achievements", "icon_gray_path", "achievements"),
        ] {
            let entries = {
                let mut statement = transaction.prepare(&format!(
                    "SELECT id, {column} FROM {table} WHERE {column} IS NOT NULL"
                ))?;
                let rows = statement.query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (row, old) in entries {
                let normalized = old.replace('\\', "/");
                let root = format!("cache/{kind}/");
                let relative = normalized
                    .rsplit_once(&root)
                    .map(|(_, suffix)| suffix)
                    .or_else(|| normalized.rsplit('/').next())
                    .unwrap_or_default();
                let name = format!("{root}{relative}");
                let source = stage.join(&name);
                let replacement = if image_entry(&name).is_some() && source.is_file() {
                    let path = directory
                        .join(&root)
                        .join(format!("restored-{id}"))
                        .join(relative);
                    fs::create_dir_all(path.parent().ok_or("Invalid artwork path.")?)?;
                    fs::copy(source, &path)?;
                    Some(path.to_string_lossy().into_owned())
                } else {
                    None
                };
                transaction.execute(
                    &format!("UPDATE {table} SET {column} = ?1 WHERE id = ?2"),
                    rusqlite::params![replacement, row],
                )?;
            }
        }
        transaction.commit()?;
    }
    let mut live = database.connection()?;
    let safety = NamedTempFile::new_in(directory)?;
    live.backup(MAIN_DB, safety.path(), None)?;
    safety.persist(directory.join(format!("vault.db.{id}.bak")))?;
    Backup::new(&incoming, &mut live)?.run_to_completion(128, Duration::from_millis(10), None)?;
    drop(incoming);
    // Rename first so a cleanup failure cannot replay the restore next time.
    let applied = directory.join(format!("restore-applied-{id}"));
    fs::rename(&stage, &applied)?;
    let _ = fs::remove_dir_all(applied);
    Ok(true)
}

pub(crate) fn quarantine(directory: &Path) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let _ = fs::rename(
        directory.join(PENDING),
        directory.join(format!("restore-failed-{stamp}")),
    );
}

fn validate(connection: &Connection) -> Result<()> {
    connection.pragma_update(None, "trusted_schema", false)?;
    let status: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if status != "ok" || connection.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("The backup database failed validation.".into());
    }
    for table in ["games", "sessions", "achievements", "settings"] {
        if !connection
            .prepare("SELECT 1 FROM sqlite_schema WHERE name = ?1 AND type = 'table'")?
            .exists([table])?
        {
            return Err("The backup is not a GameVault library.".into());
        }
    }
    Ok(())
}

fn image_entry(name: &str) -> Option<()> {
    let suffix = name
        .strip_prefix("cache/artwork/")
        .or_else(|| name.strip_prefix("cache/achievements/"))?;
    if !suffix.split('/').all(|part| {
        !part.is_empty()
            && !part.ends_with('.')
            && !reserved_device(part)
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    }) {
        return None;
    }
    let ext = Path::new(suffix).extension()?.to_str()?;
    matches!(ext, "jpg" | "png" | "jpeg" | "webp").then_some(())
}

fn reserved_device(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_restore_preserves_artwork_sessions_and_a_safety_database() {
        let source = TempDir::new().unwrap();
        let target = TempDir::new().unwrap();
        let original = Database::open_file(&source.path().join(DATABASE)).unwrap();
        let id = original
            .add_game("Original", r"C:\Games\Original.exe", "Playing", None)
            .unwrap();
        original.save_language("pt").unwrap();
        original
            .connection()
            .unwrap()
            .execute_batch(
                "INSERT INTO settings (key,value)
            VALUES ('steam_api_key','fixture-steam'),('rawg_api_key','fixture-rawg')",
            )
            .unwrap();
        let session = original.start_session(id).unwrap().unwrap();
        original.flush_session(session, 90, true).unwrap();
        let art = source
            .path()
            .join("cache")
            .join("artwork")
            .join("620_cover.jpg");
        fs::create_dir_all(art.parent().unwrap()).unwrap();
        fs::write(&art, b"artwork").unwrap();
        original
            .connection()
            .unwrap()
            .execute(
                "UPDATE games SET cover_path = ?1 WHERE id = ?2",
                rusqlite::params![art.to_string_lossy(), id],
            )
            .unwrap();
        let zip = source.path().join("backup.zip");
        export(&original, source.path(), &zip).unwrap();

        let live = Database::open_file(&target.path().join(DATABASE)).unwrap();
        live.add_game("Local", r"C:\Games\Local.exe", "Playing", None)
            .unwrap();
        stage(target.path(), &zip).unwrap();
        assert_eq!(live.games().unwrap()[0].title, "Local");
        assert!(restore(&live, target.path()).unwrap());
        assert!(!restore(&live, target.path()).unwrap());
        assert_eq!(live.language().unwrap(), "pt");
        assert!(original.rawg_api_key().unwrap().is_some());
        assert_eq!(
            live.connection()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM settings WHERE key IN ('steam_api_key','rawg_api_key')",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(live.game_sessions(id).unwrap()[0].duration_seconds, 90);
        let games = live.games().unwrap();
        assert_eq!(games[0].title, "Original");
        let cover = Path::new(games[0].cover_path.as_ref().unwrap());
        assert!(cover.starts_with(target.path()));
        assert_eq!(fs::read(cover).unwrap(), b"artwork");

        let safety = fs::read_dir(target.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "bak"))
            .unwrap();
        let saved = Connection::open_with_flags(safety, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let title: String = saved
            .query_row("SELECT title FROM games", [], |row| row.get(0))
            .unwrap();
        assert_eq!(title, "Local");
    }

    #[test]
    fn export_accepts_exact_limit_and_rejects_one_more_byte() {
        let file = NamedTempFile::new().unwrap();
        fs::write(file.path(), b"12345").unwrap();
        assert_eq!(copy_entry(file.path(), &mut io::sink(), 5).unwrap(), 5);
        assert!(copy_entry(file.path(), &mut io::sink(), 4).is_err());
    }

    #[test]
    fn archive_entry_names_are_restricted_to_cache_paths() {
        for bad in [
            "cache/artwork/../../vault.db",
            "cache/artwork/C:/file.jpg",
            "cache/artwork/folder\\evil.jpg",
            "cache/other/image.jpg",
            "cache/artwork/CON.jpg",
        ] {
            assert!(image_entry(bad).is_none());
        }
        assert!(image_entry("cache/achievements/restored-2/123_icon.jpg").is_some());
    }
}
