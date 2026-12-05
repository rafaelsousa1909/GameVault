use super::{achievements::achievement_rows, Achievement, Connection, Database};
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct LibraryStats {
    total_seconds: i64,
    total_games: i64,
    unlocked_achievements: i64,
    total_achievements: i64,
    global_milestones: Vec<Achievement>,
    top_games: Vec<TopGame>,
    daily_activity: Vec<DayActivity>,
    activity_heatmap: Vec<DayActivity>,
    genres: Vec<GenreTotal>,
    total_sessions: i64,
    average_session_seconds: i64,
}

#[derive(Serialize)]
struct TopGame {
    id: i64,
    title: String,
    cover_path: Option<String>,
    total_seconds: i64,
}

#[derive(Clone, Serialize)]
struct DayActivity {
    date: String,
    total_seconds: i64,
}

#[derive(Serialize)]
struct GenreTotal {
    genre: String,
    total_seconds: i64,
}

impl Database {
    pub fn library_stats(&self) -> Result<LibraryStats, String> {
        let connection = self.connection()?;
        library_stats(&connection, "now").map_err(|error| error.to_string())
    }
}

fn library_stats(connection: &Connection, now: &str) -> rusqlite::Result<LibraryStats> {
    let (total_seconds, total_games) = connection.query_row(
        "SELECT TOTAL(total_seconds), COUNT(*) FROM games",
        [],
        |row| Ok((row.get::<_, f64>(0)? as i64, row.get(1)?)),
    )?;
    let (unlocked_achievements, total_achievements) = connection.query_row(
        "SELECT COUNT(CASE WHEN unlocked = 1 THEN 1 END), COUNT(*) FROM achievements",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut top = connection.prepare_cached(
        "SELECT id, title, cover_path, total_seconds FROM games WHERE total_seconds > 0
         ORDER BY total_seconds DESC, title COLLATE NOCASE, id LIMIT 5",
    )?;
    let top_games = top
        .query_map([], |row| {
            Ok(TopGame {
                id: row.get(0)?,
                title: row.get(1)?,
                cover_path: row.get(2)?,
                total_seconds: row.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut days = connection.prepare_cached(
        "WITH RECURSIVE calendar(day) AS (
           SELECT date(?1, 'localtime', '-181 days')
           UNION ALL SELECT date(day, '+1 day') FROM calendar WHERE day < date(?1, 'localtime')
         ), activity AS (
           SELECT day, SUM(seconds) AS seconds FROM (
           SELECT day, seconds FROM session_days WHERE day BETWEEN date(?1, 'localtime', '-181 days') AND date(?1, 'localtime')
           UNION ALL SELECT date(started_at, 'localtime') AS day, duration_seconds AS seconds
           FROM sessions WHERE duration_seconds > 0 AND NOT EXISTS
             (SELECT 1 FROM session_days WHERE session_id = sessions.id)
             AND date(started_at, 'localtime') BETWEEN date(?1, 'localtime', '-181 days') AND date(?1, 'localtime')
           ) GROUP BY day
         )
         SELECT calendar.day, COALESCE(activity.seconds,0.0) FROM calendar
         LEFT JOIN activity USING(day) ORDER BY calendar.day",
    )?;
    let activity_heatmap: Vec<_> = days
        .query_map([now], |row| {
            Ok(DayActivity {
                date: row.get(0)?,
                total_seconds: row.get::<_, f64>(1)? as i64,
            })
        })?
        .collect::<Result<_, _>>()?;
    let daily_activity = activity_heatmap[activity_heatmap.len().saturating_sub(14)..].to_vec();
    let (total_sessions, average_session_seconds) = connection.query_row(
        "SELECT COUNT(*), CAST(ROUND(COALESCE(AVG(duration_seconds), 0)) AS INTEGER) FROM sessions",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut genres = connection.prepare_cached(
        "WITH tagged AS (
            SELECT DISTINCT games.id, TRIM(tag.value) AS genre, total_seconds
            FROM games, json_each(CASE WHEN json_valid(genres) THEN genres ELSE '[]' END) AS tag
            WHERE total_seconds > 0 AND tag.type = 'text' AND TRIM(tag.value) <> ''
         )
         SELECT genre, SUM(total_seconds) AS seconds FROM tagged
         GROUP BY genre ORDER BY seconds DESC, genre COLLATE NOCASE",
    )?;
    let genres = genres
        .query_map([], |row| {
            Ok(GenreTotal {
                genre: row.get(0)?,
                total_seconds: row.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(LibraryStats {
        total_seconds,
        total_games,
        unlocked_achievements,
        total_achievements,
        global_milestones: achievement_rows(connection, None)?,
        top_games,
        daily_activity,
        activity_heatmap,
        genres,
        total_sessions,
        average_session_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn backlog_entries_count_toward_collector_without_adding_playtime() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        for app_id in 1..=5 {
            db.add_backlog_game("Future game", app_id).unwrap();
        }
        let (_, unlocks) = db.library_milestones(false).unwrap();
        let stats = db.library_stats().unwrap();
        assert_eq!(stats.total_games, 5);
        assert_eq!(stats.total_seconds, 0);
        assert!(stats.top_games.is_empty());
        assert!(unlocks.iter().any(|entry| entry.title == "Collector"));
    }

    #[test]
    fn session_edits_keep_daily_counts_and_game_total_in_sync() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        let id = db
            .add_game("Game", r"C:\Games\Game.exe", "Playing", None)
            .unwrap();
        let session = db.start_session(id).unwrap().unwrap();
        assert!(db.change_session(id, session, None).is_err());
        let days = [("2026-03-14".into(), 600), ("2026-03-15".into(), 1800)].into();
        db.flush_session_days(session, 2400, true, &days).unwrap();
        db.change_session(id, session, Some(900)).unwrap();
        let stats = library_stats(&db.connection().unwrap(), "2026-03-15T12:00:00Z").unwrap();
        assert_eq!(stats.total_seconds, 900);
        assert_eq!(stats.daily_activity[12].total_seconds, 600);
        assert_eq!(stats.daily_activity[13].total_seconds, 300);
        db.change_session(id, session, None).unwrap();
        assert_eq!(db.games().unwrap()[0].total_seconds, 0);
        assert!(db.game_sessions(id).unwrap().is_empty());
    }

    #[test]
    fn calendar_includes_empty_days_and_manual_totals_do_not_change_sessions() {
        let database = Database::open_file(Path::new(":memory:")).unwrap();
        let id = database
            .add_game("Original", r"C:\Games\Original.exe", "Playing", None)
            .unwrap();
        let other = database
            .add_game("Other", r"D:\Moved\Other.exe", "Playing", None)
            .unwrap();
        assert!(database
            .edit_game(id, "Duplicate", r"d:/moved/OTHER.EXE", None)
            .is_err());
        database
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO sessions (game_id, started_at, ended_at, duration_seconds)
             VALUES (?1, '2026-03-15T12:00:00Z', '2026-03-15T12:02:00Z', 120)",
                [id],
            )
            .unwrap();
        database
            .edit_game(id, "Updated", r"D:\Moved\Updated.exe", Some(3600))
            .unwrap();
        database
            .edit_game(other, "Other", r"D:\Moved\Other.exe", Some(42))
            .unwrap();
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE games SET genres = '[\"Action\", \"Adventure\", \"Action\"]' WHERE id = ?1",
                [id],
            )
            .unwrap();
        database
            .edit_game(id, "Updated", r"D:\Moved\Updated.exe", None)
            .unwrap();
        database.library_milestones(true).unwrap();
        let connection = database.connection().unwrap();
        let stats = library_stats(&connection, "2026-03-15T12:00:00Z").unwrap();
        assert_eq!((stats.total_seconds, stats.total_games), (3642, 2));
        assert_eq!(
            (stats.unlocked_achievements, stats.total_achievements),
            (1, 2)
        );
        assert_eq!(stats.top_games[0].title, "Updated");
        assert_eq!(stats.daily_activity.len(), 14);
        assert!(stats.daily_activity[..13]
            .iter()
            .all(|day| day.total_seconds == 0));
        assert_eq!(stats.daily_activity[13].total_seconds, 120);
        assert_eq!(stats.activity_heatmap.len(), 182);
        assert_eq!(stats.activity_heatmap[181].total_seconds, 120);
        assert_eq!(
            (stats.total_sessions, stats.average_session_seconds),
            (1, 120)
        );
        assert_eq!(stats.genres.len(), 2);
        assert_eq!(
            (&stats.genres[0].genre[..], stats.genres[0].total_seconds),
            ("Action", 3600)
        );
        assert_eq!(stats.global_milestones.len(), 2);
    }
}
