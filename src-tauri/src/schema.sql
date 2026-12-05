PRAGMA busy_timeout = 5000;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS games (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    exe_name TEXT NOT NULL,
    exe_path TEXT,
    cover_path TEXT,
    banner_path TEXT,
    status TEXT DEFAULT 'Playing',
    total_seconds INTEGER DEFAULT 0,
    last_played TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    duration_seconds INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS achievements (
    id INTEGER PRIMARY KEY,
    game_id INTEGER REFERENCES games(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    description TEXT,
    icon_path TEXT,
    source TEXT NOT NULL DEFAULT 'custom',
    external_id TEXT,
    unlocked INTEGER NOT NULL DEFAULT 0,
    unlocked_at TEXT
);

CREATE TABLE IF NOT EXISTS session_days (
    session_id INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    seconds INTEGER NOT NULL,
    PRIMARY KEY (session_id, day)
);

CREATE INDEX IF NOT EXISTS sessions_game_started ON sessions (game_id, started_at DESC);

CREATE TABLE IF NOT EXISTS xbox_titles (
    account TEXT NOT NULL,
    title_id INTEGER NOT NULL,
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    minutes INTEGER,
    PRIMARY KEY (account, title_id)
);
CREATE INDEX IF NOT EXISTS xbox_titles_game ON xbox_titles(game_id);
