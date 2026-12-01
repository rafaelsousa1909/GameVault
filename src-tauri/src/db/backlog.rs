use rusqlite::{Connection, TransactionBehavior};

pub(super) fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let sql: String = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'games'",
        [],
        |row| row.get(0),
    )?;
    let normalized = sql.to_ascii_lowercase();
    let needs_rebuild = normalized
        .split("exe_path")
        .nth(1)
        .and_then(|column| column.split(',').next())
        .is_some_and(|column| column.contains("not null") || column.contains("unique"));
    if needs_rebuild {
        connection.pragma_update(None, "foreign_keys", false)?;
        let result = rebuild_games(connection);
        let restored = connection.pragma_update(None, "foreign_keys", true);
        result.and(restored)?;
    }
    connection.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS games_executable ON games(exe_path) WHERE launch_args IS NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS games_rom_launch ON games(exe_path COLLATE NOCASE, launch_args) WHERE launch_args IS NOT NULL;",
    )
}

fn rebuild_games(connection: &mut Connection) -> rusqlite::Result<()> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let sql: String = tx.query_row(
        "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'games'",
        [],
        |row| row.get(0),
    )?;
    let schema_error = || rusqlite::Error::InvalidParameterName("Unexpected games schema".into());
    let start = sql.find('(').ok_or_else(schema_error)?;
    let definitions = &sql[start..];
    let normalized = definitions.to_ascii_lowercase();
    let path_start = normalized.find("exe_path").ok_or_else(schema_error)?;
    let path_definition = normalized[path_start..]
        .split(',')
        .next()
        .ok_or_else(schema_error)?;
    let mut definition = definitions[path_start..path_start + path_definition.len()].to_owned();
    for constraint in ["not null", "unique"] {
        if let Some(start) = definition.to_ascii_lowercase().find(constraint) {
            definition.replace_range(start..start + constraint.len(), "");
        }
    }
    let create = format!(
        "CREATE TABLE games_backlog_migration {}{}{}",
        &definitions[..path_start],
        definition,
        &definitions[path_start + path_definition.len()..]
    );
    let objects = {
        let mut query = tx.prepare(
            "SELECT sql FROM sqlite_schema WHERE tbl_name = 'games'
             AND type IN ('index', 'trigger') AND sql IS NOT NULL",
        )?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    tx.execute_batch(&create)?;
    tx.execute_batch(
        "INSERT INTO games_backlog_migration SELECT * FROM games;
         INSERT INTO sqlite_sequence (name, seq)
             SELECT 'games_backlog_migration', seq FROM sqlite_sequence
             WHERE name = 'games' AND NOT EXISTS (
                 SELECT 1 FROM sqlite_sequence WHERE name = 'games_backlog_migration'
             );
         UPDATE sqlite_sequence SET seq = MAX(seq, COALESCE(
             (SELECT seq FROM sqlite_sequence WHERE name = 'games'), 0))
             WHERE name = 'games_backlog_migration';
         DROP TABLE games;
         ALTER TABLE games_backlog_migration RENAME TO games;",
    )?;
    for sql in objects {
        tx.execute_batch(&sql)?;
    }
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(rusqlite::Error::InvalidParameterName(
            "The migrated library failed its foreign key check".into(),
        ));
    }
    tx.commit()
}
