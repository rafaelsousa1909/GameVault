use super::*;
use crate::xbox::{Award, Title};

impl Database {
    pub fn xbox_only(&self, id: i64) -> Result<bool, String> {
        self.connection()?.query_row("SELECT EXISTS(SELECT 1 FROM xbox_titles x JOIN games g ON g.id=x.game_id WHERE g.id=?1 AND g.steam_app_id IS NULL)",[id],|r|r.get(0)).map_err(|e|e.to_string())
    }
    pub fn save_xbox(
        &self,
        xuid: u64,
        title: &Title,
        minutes: Option<u32>,
        awards: Option<&[Award]>,
    ) -> Result<i64, String> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(|e| e.to_string())?;
        let id = save(&tx, &xuid.to_string(), title, minutes, awards).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(id)
    }
}
fn save(
    tx: &rusqlite::Transaction<'_>,
    account: &str,
    title: &Title,
    minutes: Option<u32>,
    awards: Option<&[Award]>,
) -> rusqlite::Result<i64> {
    let existing: Option<(i64, Option<u32>)> = tx
        .query_row(
            "SELECT game_id,minutes FROM xbox_titles WHERE account=?1 AND title_id=?2",
            params![account, title.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (id, previous) = if let Some(row) = existing {
        row
    } else {
        tx.execute("INSERT INTO games(title,exe_name,status,created_at,metadata_source) VALUES(?1,'','Playing',strftime('%Y-%m-%dT%H:%M:%fZ','now'),'Xbox')",[&title.name])?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO xbox_titles(account,title_id,game_id) VALUES(?1,?2,?3)",
            params![account, title.id, id],
        )?;
        (id, None)
    };
    if let Some(minutes) = minutes.filter(|m| previous.is_none_or(|old| *m > old)) {
        tx.execute(
            "UPDATE games SET total_seconds=MAX(COALESCE(total_seconds,0),?2) WHERE id=?1",
            params![id, i64::from(minutes) * 60],
        )?;
        tx.execute(
            "UPDATE xbox_titles SET minutes=?3 WHERE account=?1 AND title_id=?2",
            params![account, title.id, minutes],
        )?;
    }
    if let Some(awards) = awards {
        for award in awards {
            let key = format!("xbox:{account}:{}:{}", title.id, award.id);
            tx.execute("INSERT INTO achievements(game_id,api_name,title,description,source,unlocked,unlocked_at) VALUES(?1,?2,?3,?4,'xbox',?5,?6)
            ON CONFLICT(game_id,api_name) WHERE api_name IS NOT NULL DO UPDATE SET title=excluded.title,description=excluded.description,
            unlocked=MAX(achievements.unlocked,excluded.unlocked),unlocked_at=COALESCE(achievements.unlocked_at,excluded.unlocked_at)",params![id,key,award.name,award.description,award.unlocked,award.date])?;
        }
        tx.execute("UPDATE games SET achievements_checked=1,sync_issue=NULL,sync_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",[id])?;
    }
    Ok(id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reimport_keeps_local_sessions_unlocks_and_account_identity() {
        let db = Database::open_file(Path::new(":memory:")).unwrap();
        let title = Title {
            id: 1,
            name: "Example game".into(),
            minutes: None,
            legacy: false,
        };
        let award = Award {
            id: "1".into(),
            name: "First".into(),
            description: String::new(),
            unlocked: true,
            date: None,
        };
        let id = db.save_xbox(42, &title, Some(90), Some(&[award])).unwrap();
        db.link_game_executable(id, r"C:\Games\Example.exe")
            .unwrap();
        let session = db.start_session(id).unwrap().unwrap();
        db.flush_session(session, 60, true).unwrap();
        assert_eq!(id, db.save_xbox(42, &title, Some(90), None).unwrap());
        assert_eq!(id, db.save_xbox(42, &title, None, Some(&[])).unwrap());
        let game = db.games().unwrap().pop().unwrap();
        assert_eq!(game.total_seconds, 5460);
        assert_eq!(game.unlocked_achievements, 1);
        assert_ne!(id, db.save_xbox(43, &title, None, None).unwrap());
        assert!(db.game_sessions(id).unwrap().len() == 1);
    }
}
