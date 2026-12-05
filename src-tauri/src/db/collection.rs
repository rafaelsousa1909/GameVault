use super::*;
type Result<T> = std::result::Result<T, String>;

impl Database {
    pub fn bulk_status(&self, ids: &[i64], status: &str) -> Result<()> {
        if !matches!(status, "Playing" | "Completed" | "Backlog" | "Dropped") {
            return Err("Select a valid game status.".into());
        }
        let mut conn = self.connection()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for id in ids {
            let count=tx.execute("UPDATE games SET status=?2,next_rank=CASE WHEN ?2='Backlog' THEN next_rank END WHERE id=?1",params![id,status]).map_err(|e|e.to_string())?;
            if count != 1 {
                return Err("This game is no longer in your library.".into());
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn prioritize(&self, id: i64, position: Option<usize>) -> Result<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut order = {
            let mut query=tx.prepare("SELECT id FROM games WHERE next_rank IS NOT NULL AND status='Backlog' AND id<>?1 ORDER BY next_rank,id").map_err(|e|e.to_string())?;
            let rows = query
                .query_map([id], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<rusqlite::Result<Vec<i64>>>()
                .map_err(|e| e.to_string())?
        };
        if let Some(index) = position {
            if order.len() >= 3 {
                return Err("Up next is full.".into());
            }
            let backlog = tx
                .query_row(
                    "SELECT status='Backlog' FROM games WHERE id=?1",
                    [id],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(|e| e.to_string())?;
            if !backlog {
                return Err("Choose a backlog game.".into());
            }
            order.insert(index.min(order.len()), id);
        }
        tx.execute(
            "UPDATE games SET next_rank=NULL WHERE next_rank IS NOT NULL",
            [],
        )
        .map_err(|e| e.to_string())?;
        for (index, id) in order.iter().enumerate() {
            tx.execute(
                "UPDATE games SET next_rank=?2 WHERE id=?1",
                params![id, index as i64 + 1],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn import_prior(&self, id: i64, app: i64, seconds: i64) -> Result<()> {
        let count=self.connection()?.execute("UPDATE games SET steam_prior=MAX(0,?3-total_seconds),
            total_seconds=MAX(total_seconds,?3) WHERE id=?1 AND steam_app_id=?2 AND steam_prior IS NULL", params![id,app,seconds]).map_err(|e|e.to_string())?;
        if count == 0 {
            return Err("Steam history was already imported or the game changed.".into());
        }
        Ok(())
    }

    pub fn record_sync(&self, id: i64, issue: Option<&str>) -> Result<()> {
        self.connection()?.execute("UPDATE games SET sync_issue=?2,sync_at=CASE WHEN ?2 IS NULL THEN strftime('%Y-%m-%dT%H:%M:%fZ','now') ELSE sync_at END WHERE id=?1",params![id,issue]).map_err(|e|e.to_string())?;
        Ok(())
    }

    pub fn merge_entries(&self, keep: i64, remove: i64, other_cover: bool) -> Result<()> {
        if keep == remove {
            return Err("Select two different games.".into());
        }
        let mut conn = self.connection()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let (exe, name, args): (Option<String>, String, Option<String>) = tx
            .query_row(
                "SELECT exe_path,exe_name,launch_args FROM games WHERE id=?1",
                [remove],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let exists = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE id=?1)",
                [keep],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err("This game is no longer in your library.".into());
        }
        tx.execute("UPDATE games SET exe_path=NULL WHERE id=?1", [remove])
            .map_err(|e| e.to_string())?;
        tx.execute("UPDATE games AS a SET exe_path=COALESCE(a.exe_path,?3),exe_name=CASE WHEN a.exe_path IS NULL THEN ?4 ELSE a.exe_name END,
          launch_args=CASE WHEN a.exe_path IS NULL THEN ?5 ELSE a.launch_args END,
          total_seconds=a.total_seconds+b.total_seconds-MIN(COALESCE(a.steam_prior,0),COALESCE(b.steam_prior,0)),
          steam_prior=CASE WHEN a.steam_prior IS NOT NULL OR b.steam_prior IS NOT NULL THEN MAX(COALESCE(a.steam_prior,0),COALESCE(b.steam_prior,0)) END,
          steam_app_id=COALESCE(a.steam_app_id,b.steam_app_id),
          last_played=COALESCE(MAX(a.last_played,b.last_played),a.last_played,b.last_played),
          cover_path=CASE WHEN ?6 THEN COALESCE(b.cover_path,a.cover_path) ELSE COALESCE(a.cover_path,b.cover_path) END,
          cover_url=CASE WHEN ?6 THEN COALESCE(b.cover_url,a.cover_url) ELSE COALESCE(a.cover_url,b.cover_url) END
          FROM games b WHERE a.id=?1 AND b.id=?2",params![keep,remove,exe,name,args,other_cover]).map_err(|e|e.to_string())?;
        tx.execute(
            "UPDATE sessions SET game_id=?1 WHERE game_id=?2",
            params![keep, remove],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("UPDATE achievements AS a SET unlocked=MAX(a.unlocked,b.unlocked),unlocked_at=COALESCE(a.unlocked_at,b.unlocked_at)
          FROM achievements b WHERE a.game_id=?1 AND b.game_id=?2 AND a.api_name=b.api_name",params![keep,remove]).map_err(|e|e.to_string())?;
        tx.execute(
            "UPDATE OR IGNORE achievements SET game_id=?1 WHERE game_id=?2",
            params![keep, remove],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE xbox_titles SET game_id=?1 WHERE game_id=?2",
            params![keep, remove],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM games WHERE id=?1", [remove])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.catalog_revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installing_a_backlog_game_keeps_its_id_and_steam_history_is_idempotent() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        let id = db.add_backlog_game("Portal", 400).unwrap();
        db.prioritize(id, Some(0)).unwrap();
        let linked = db
            .add_game("Portal", r"C:\Games\portal.exe", "Playing", Some(400))
            .unwrap();
        assert_eq!(id, linked);
        let session = db.start_session(id).unwrap().unwrap();
        db.flush_session(session, 1800, true).unwrap();
        db.import_prior(id, 400, 7200).unwrap();
        assert!(db.import_prior(id, 400, 7200).is_err());
        let game = db.games().unwrap().pop().unwrap();
        assert_eq!(game.steam_prior, Some(5400));
        assert_eq!(game.total_seconds, 7200);
        assert!(game.next_rank.is_none());
    }

    #[test]
    fn queue_reorders_three_and_bulk_updates_roll_back_together() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        let ids: Vec<_> = (1..=4)
            .map(|id| db.add_backlog_game("Game", id).unwrap())
            .collect();
        for id in &ids[..3] {
            db.prioritize(*id, Some(3)).unwrap();
        }
        assert!(db.prioritize(ids[3], Some(0)).is_err());
        db.prioritize(ids[2], Some(0)).unwrap();
        assert!(db.bulk_status(&[ids[2], -1], "Completed").is_err());
        let first = db
            .games()
            .unwrap()
            .into_iter()
            .find(|g| g.next_rank == Some(1))
            .unwrap();
        assert_eq!(first.id, ids[2]);
        db.bulk_status(&ids[..3], "Completed").unwrap();
        assert!(db.games().unwrap().iter().all(|g| g.next_rank.is_none()));
    }

    #[test]
    fn merge_preserves_launch_path_sessions_cover_and_unlocks() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        let keep = db.add_manual_backlog_entry("Portal", None, None).unwrap();
        let remove = db
            .add_game("Portal", r"C:\Games\portal.exe", "Playing", Some(400))
            .unwrap();
        let session = db.start_session(remove).unwrap().unwrap();
        db.flush_session(session, 90, true).unwrap();
        {
            let conn = db.connection().unwrap();
            conn.execute(
                "UPDATE games SET cover_path='cover.jpg' WHERE id=?1",
                [remove],
            )
            .unwrap();
            for (id, unlocked) in [(keep, 0), (remove, 1)] {
                conn.execute("INSERT INTO achievements(game_id,api_name,title,unlocked) VALUES(?1,'shared','Shared',?2)",params![id,unlocked]).unwrap();
            }
        }
        db.merge_entries(keep, remove, true).unwrap();
        let games = db.games().unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].exe_path.as_deref(), Some(r"C:\Games\portal.exe"));
        assert_eq!(games[0].cover_path.as_deref(), Some("cover.jpg"));
        assert_eq!(games[0].unlocked_achievements, 1);
        assert_eq!(games[0].total_seconds, 90);
        assert_eq!(db.game_sessions(keep).unwrap()[0].id, session);
    }
}
