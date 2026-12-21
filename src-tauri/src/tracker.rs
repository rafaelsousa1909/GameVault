use crate::{
    achievements,
    db::{Database, TrackedGame},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    io,
    mem::size_of,
    process::Child,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE},
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            SystemInformation::{GetLocalTime, GetTickCount64},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
        },
    },
};

const TICK_INTERVAL: Duration = Duration::from_secs(3);
const MAX_TICK: Duration = Duration::from_secs(5);
const FLUSH_INTERVAL: Duration = Duration::from_secs(60);
const AFK_THRESHOLD_MS: u32 = 180_000;

#[derive(Clone, Serialize)]
pub(crate) struct TrackingStatus {
    pub game_id: i64,
    pub title: String,
    pub session_seconds: u64,
    pub manual_pause: bool,
    pub is_paused: bool,
    #[serde(skip)]
    pub started_epoch: i64,
}

type LiveStatus = Arc<Mutex<Option<TrackingStatus>>>;
enum Request {
    Toggle(i64),
    Quit(mpsc::Sender<Result<(), String>>),
    Flush(mpsc::Sender<Result<(), String>>),
}
type RomProcesses = Arc<Mutex<HashMap<u32, (i64, Child)>>>;

pub(crate) struct Tracker {
    status: LiveStatus,
    quit: mpsc::Sender<Request>,
    roms: RomProcesses,
}

impl Tracker {
    pub fn start(app: AppHandle, database: Database, night_owl: bool) -> io::Result<Self> {
        let status = LiveStatus::default();
        let worker_status = status.clone();
        let (quit, requests) = mpsc::channel();
        let roms = RomProcesses::default();
        let worker_roms = roms.clone();
        thread::Builder::new()
            .name("gamevault-tracker".into())
            .spawn(move || {
                Worker::new(app, database, worker_status, night_owl, worker_roms).run(requests)
            })?;
        Ok(Self { status, quit, roms })
    }

    pub fn register_rom(&self, game_id: i64, child: Child) {
        self.roms
            .lock()
            .expect("ROM process lock")
            .insert(child.id(), (game_id, child));
    }

    pub fn toggle_pause(&self) {
        if let Ok(Some(status)) = self.status() {
            let _ = self.quit.send(Request::Toggle(status.game_id));
        }
    }
    pub fn status(&self) -> Result<Option<TrackingStatus>, String> {
        self.status
            .lock()
            .map(|status| status.clone())
            .map_err(|_| "The GameVault tracker status lock was poisoned.".into())
    }

    pub fn shutdown(&self) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.quit
            .send(Request::Quit(reply))
            .map_err(|error| error.to_string())?;
        result.recv().map_err(|error| error.to_string())?
    }

    pub fn flush(&self) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.quit
            .send(Request::Flush(reply))
            .map_err(|error| error.to_string())?;
        result.recv().map_err(|error| error.to_string())?
    }
}

struct ActiveSession {
    id: i64,
    pid: u32,
    status: TrackingStatus,
    elapsed: Duration,
    daily: HashMap<String, i64>,
    last_flush: Instant,
    finished: bool,
}

impl ActiveSession {
    fn update(
        &mut self,
        focused: bool,
        idle_ms: u32,
        elapsed: Duration,
        now: chrono::DateTime<chrono::Local>,
    ) {
        self.status.is_paused =
            self.status.manual_pause || (!focused && idle_ms > AFK_THRESHOLD_MS);
        if !self.status.is_paused {
            let previous = self.status.session_seconds;
            self.elapsed += elapsed.min(MAX_TICK);
            self.status.session_seconds = self.elapsed.as_secs();
            let delta = self.status.session_seconds - previous;
            for offset in 1..=delta {
                let day = (now - chrono::Duration::seconds(offset as i64)).date_naive();
                *self.daily.entry(day.to_string()).or_default() += 1;
            }
        }
    }

    fn flush(&self, database: &Database, finished: bool) -> Result<(), String> {
        database.flush_session_days(
            self.id,
            self.status.session_seconds as i64,
            finished,
            &self.daily,
        )
    }
}

struct Candidate {
    game: TrackedGame,
    name: Vec<u16>,
    path: Vec<u16>,
}

impl From<TrackedGame> for Candidate {
    fn from(game: TrackedGame) -> Self {
        let name = game.exe_name.encode_utf16().collect();
        let path = game.exe_path.replace('/', "\\").encode_utf16().collect();
        Self { game, name, path }
    }
}

struct Worker {
    app: AppHandle,
    night_owl: bool,
    database: Database,
    status: LiveStatus,
    active: Option<ActiveSession>,
    catalog: Vec<Candidate>,
    paused: std::collections::HashSet<(i64, u32)>,
    revision: Option<u64>,
    path_buffer: Vec<u16>,
    roms: RomProcesses,
}

impl Worker {
    fn new(
        app: AppHandle,
        database: Database,
        status: LiveStatus,
        night_owl: bool,
        roms: RomProcesses,
    ) -> Self {
        Self {
            app,
            night_owl,
            database,
            status,
            active: None,
            catalog: Vec::new(),
            paused: Default::default(),
            revision: None,
            path_buffer: Vec::new(),
            roms,
        }
    }

    fn run(mut self, requests: mpsc::Receiver<Request>) {
        let mut last_tick = Instant::now();
        let mut next_tick = last_tick;
        let mut tray_state = None;
        loop {
            match requests.recv_timeout(next_tick.saturating_duration_since(Instant::now())) {
                Ok(Request::Toggle(id)) => {
                    if let Some(s) = self.active.as_mut().filter(|s| s.status.game_id == id) {
                        let key = (id, s.pid);
                        if !self.paused.remove(&key) {
                            self.paused.insert(key);
                        }
                        s.status.manual_pause = self.paused.contains(&key);
                        last_tick = Instant::now();
                    }
                }
                Ok(Request::Flush(reply)) => {
                    let result = self
                        .active
                        .as_ref()
                        .map_or(Ok(()), |session| session.flush(&self.database, false));
                    let _ = reply.send(result);
                }
                Ok(Request::Quit(reply)) => {
                    let result = self.finish_session(false);
                    let stop = result.is_ok();
                    let _ = reply.send(result);
                    if stop {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Err(error) = self.finish_session(false) {
                        eprintln!("Could not flush the last session: {error}");
                    }
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if let Err(error) = self.tick(now, now.duration_since(last_tick)) {
                        eprintln!("GameVault tracker: {error}");
                    }
                    let state = self.active.as_ref().map(|s| {
                        (
                            s.status.game_id,
                            s.status.session_seconds / 60,
                            s.status.is_paused,
                            s.status.manual_pause,
                        )
                    });
                    if state != tray_state {
                        tray_state = state;
                        let app = self.app.clone();
                        let _ = self
                            .app
                            .run_on_main_thread(move || crate::tray::refresh_tracking(&app));
                    }
                    last_tick = now;
                    next_tick = now + TICK_INTERVAL;
                }
            }
        }
    }

    fn tick(&mut self, now: Instant, elapsed: Duration) -> Result<(), String> {
        let revision = self.database.catalog_revision();
        if self.revision != Some(revision) {
            self.catalog = self
                .database
                .tracked_games()?
                .into_iter()
                .map(Candidate::from)
                .collect();
            if let Some(session) = self.active.as_mut() {
                if let Some(game) = self
                    .catalog
                    .iter()
                    .find(|candidate| candidate.game.id == session.status.game_id)
                {
                    if session.status.title != game.game.title {
                        session.status.title.clone_from(&game.game.title);
                        if let Some(status) =
                            self.status.lock().expect("tracker status lock").as_mut()
                        {
                            status.title.clone_from(&game.game.title);
                        }
                    }
                }
            }
            self.revision = Some(revision);
        }
        if self.active.as_ref().is_some_and(|session| session.finished) {
            self.finish_session(true)?;
        }
        if self.catalog.is_empty() {
            return self.finish_session(true);
        }

        let foreground = foreground_pid();
        let current = self
            .active
            .as_ref()
            .map(|session| (session.status.game_id, session.pid));
        let roms = {
            let mut roms = self.roms.lock().expect("ROM process lock");
            roms.retain(|_, (_, process)| matches!(process.try_wait(), Ok(None)));
            roms.iter().map(|(&pid, (id, _))| (pid, *id)).collect()
        };
        let scan = scan_processes(
            &self.catalog,
            &mut self.path_buffer,
            foreground,
            current,
            &roms,
        )
        .map_err(|error| error.to_string())?;
        self.paused.retain(|pair| scan.running.contains(pair));
        let focused_game = scan
            .next
            .as_ref()
            .filter(|p| p.focused)
            .map(|p| self.catalog[p.candidate].game.id);
        if keep_session(scan.current_running, current.map(|p| p.0), focused_game) {
            let session = self
                .active
                .as_mut()
                .expect("a running session already exists");
            let idle = if scan.current_focused { 0 } else { idle_ms() };
            session.update(scan.current_focused, idle, elapsed, chrono::Local::now());
            if let Some(status) = self.status.lock().expect("tracker status lock").as_mut() {
                status.session_seconds = session.status.session_seconds;
                status.is_paused = session.status.is_paused;
                status.manual_pause = session.status.manual_pause;
            }
            if now.duration_since(session.last_flush) >= FLUSH_INTERVAL {
                session.flush(&self.database, false)?;
                session.last_flush = now;
                let game_id = session.status.game_id;
                let seconds = session.status.session_seconds as i64;
                save_milestones(&self.app, &self.database, game_id, seconds, true);
            }
            if !self.night_owl
                && !session.status.is_paused
                && session.status.session_seconds > 0
                && (2..5).contains(&unsafe { GetLocalTime() }.wHour)
            {
                match self.database.library_milestones(true) {
                    Ok((unlocked, unlocks)) => {
                        self.night_owl = unlocked;
                        if !unlocks.is_empty() {
                            achievements::publish(&self.app, None, unlocks, true);
                        }
                    }
                    Err(error) => eprintln!("GameVault Night Owl: {error}"),
                }
            }
            return Ok(());
        }

        self.finish_session(!scan.current_running)?;
        if let Some(process) = scan.next {
            let game = &self.catalog[process.candidate].game;
            if let Some(id) = self.database.start_session(game.id)? {
                let status = TrackingStatus {
                    game_id: game.id,
                    title: game.title.clone(),
                    session_seconds: 0,
                    manual_pause: self.paused.contains(&(game.id, process.pid)),
                    is_paused: self.paused.contains(&(game.id, process.pid))
                        || !process.focused && idle_ms() > AFK_THRESHOLD_MS,
                    started_epoch: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64,
                };
                *self.status.lock().expect("tracker status lock") = Some(status.clone());
                self.app
                    .state::<crate::discord::Presence>()
                    .session(Some(status.clone()));
                self.active = Some(ActiveSession {
                    id,
                    pid: process.pid,
                    status,
                    elapsed: Duration::ZERO,
                    daily: HashMap::new(),
                    last_flush: now,
                    finished: false,
                });
            }
        }
        Ok(())
    }

    fn finish_session(&mut self, process_ended: bool) -> Result<(), String> {
        if let Some(session) = self.active.as_mut() {
            session.finished = true;
            session.flush(&self.database, true)?;
            let game_id = session.status.game_id;
            save_milestones(
                &self.app,
                &self.database,
                game_id,
                session.status.session_seconds as i64,
                process_ended,
            );
            if process_ended {
                achievements::sync_after_exit(
                    self.app.clone(),
                    self.database.clone(),
                    game_id,
                    session.status.started_epoch,
                );
                crate::gdrive::trigger_auto_backup(self.app.clone(), self.database.clone());
            }
            *self.status.lock().expect("tracker status lock") = None;
            self.app.state::<crate::discord::Presence>().session(None);
            self.active = None;
        }
        Ok(())
    }
}

fn save_milestones(app: &AppHandle, database: &Database, game_id: i64, seconds: i64, notify: bool) {
    if notify {
        let _ = app.emit("library-stats-changed", ());
    }
    match database.game_milestones(game_id, seconds) {
        Ok(unlocks) if notify && !unlocks.is_empty() => {
            achievements::publish(app, Some(game_id), unlocks, true)
        }
        Ok(_) => {}
        Err(error) => eprintln!("GameVault milestones: {error}"),
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // All owned handles come from successful Win32 snapshot or process opens.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn same_windows_string(left: &[u16], right: &[u16]) -> bool {
    left.len() == right.len() && unsafe { CompareStringOrdinal(left, right, true) == CSTR_EQUAL }
}

fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe {
        let window = GetForegroundWindow();
        if !window.is_invalid() {
            GetWindowThreadProcessId(window, Some(&mut pid));
        }
    }
    pid
}

fn idle_ms() -> u32 {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetLastInputInfo(&mut input).as_bool() {
            // LASTINPUTINFO exposes the low 32 bits of the system tick counter.
            (GetTickCount64() as u32).wrapping_sub(input.dwTime)
        } else {
            0
        }
    }
}

fn keep_session(running: bool, active: Option<i64>, focused: Option<i64>) -> bool {
    running && (focused.is_none() || focused == active)
}

struct ProcessMatch {
    candidate: usize,
    pid: u32,
    focused: bool,
}

#[derive(Default)]
struct Scan {
    running: Vec<(i64, u32)>,
    current_running: bool,
    current_focused: bool,
    next: Option<ProcessMatch>,
}

fn scan_processes(
    catalog: &[Candidate],
    path_buffer: &mut Vec<u16>,
    foreground: u32,
    current: Option<(i64, u32)>,
    roms: &HashMap<u32, i64>,
) -> windows::core::Result<Scan> {
    let snapshot = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? });
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut scan = Scan::default();
    let mut entry_result = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    loop {
        match entry_result {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(scan),
            Err(error) => return Err(error),
        }
        let pid = entry.th32ProcessID;
        let name = entry
            .szExeFile
            .split(|character| *character == 0)
            .next()
            .unwrap_or_default();
        let candidate = match roms.get(&pid) {
            Some(id) => catalog
                .iter()
                .position(|candidate| candidate.game.is_rom && candidate.game.id == *id),
            None => match_process(catalog, path_buffer, pid, name, current),
        };
        if let Some(candidate) = candidate {
            let game_id = catalog[candidate].game.id;
            scan.running.push((game_id, pid));
            let focused = pid == foreground;
            if current.is_some_and(|(active_game, _)| active_game == game_id) {
                scan.current_running |= current == Some((game_id, pid));
                scan.current_focused |= focused;
            }
            if scan.next.as_ref().is_none_or(|next| {
                (!focused, candidate, pid) < (!next.focused, next.candidate, next.pid)
            }) {
                scan.next = Some(ProcessMatch {
                    candidate,
                    pid,
                    focused,
                });
            }
        }
        entry_result = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
}

fn match_process(
    catalog: &[Candidate],
    path_buffer: &mut Vec<u16>,
    pid: u32,
    name: &[u16],
    current: Option<(i64, u32)>,
) -> Option<usize> {
    let mut candidates = catalog
        .iter()
        .enumerate()
        .filter(|(_, candidate)| {
            !candidate.game.is_rom && same_windows_string(name, &candidate.name)
        })
        .peekable();
    candidates.peek()?;

    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        // A protected process may only expose its executable name in the snapshot.
        return candidates
            .min_by_key(|(_, candidate)| current.is_none_or(|(id, _)| id != candidate.game.id))
            .map(|(index, _)| index);
    };
    let process = OwnedHandle(handle);
    if path_buffer.is_empty() {
        path_buffer.resize(32_768, 0);
    }
    let mut length = path_buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(path_buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let path = &path_buffer[..length as usize];
    candidates
        .find(|(_, candidate)| same_windows_string(path, &candidate.path))
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_switches_between_two_running_games() {
        assert!(!keep_session(true, Some(1), Some(2)));
        assert!(keep_session(true, Some(2), Some(2)));
        assert!(keep_session(true, Some(2), None));
        assert!(!keep_session(true, Some(2), Some(1)));
    }

    #[test]
    fn focus_overrides_afk_and_long_ticks_are_clamped() {
        let mut session = ActiveSession {
            id: 1,
            pid: 1,
            status: TrackingStatus {
                game_id: 1,
                title: "Test Game".into(),
                session_seconds: 0,
                manual_pause: false,
                is_paused: false,
                started_epoch: 0,
            },
            elapsed: Duration::ZERO,
            daily: HashMap::new(),
            last_flush: Instant::now(),
            finished: false,
        };
        use chrono::TimeZone;
        let midnight = chrono::Local
            .with_ymd_and_hms(2026, 2, 12, 0, 0, 2)
            .unwrap();
        session.update(true, 181_000, Duration::from_secs(3_600), midnight);
        assert_eq!(session.daily["2026-02-11"], 3);
        assert_eq!(session.daily["2026-02-12"], 2);
        assert_eq!(session.status.session_seconds, 5);
        assert!(!session.status.is_paused);

        session.update(false, 180_001, TICK_INTERVAL, midnight);
        assert_eq!(session.status.session_seconds, 5);
        assert!(session.status.is_paused);

        session.update(false, 180_000, TICK_INTERVAL, midnight);
        assert_eq!(session.status.session_seconds, 8);
        assert!(!session.status.is_paused);
    }
}
