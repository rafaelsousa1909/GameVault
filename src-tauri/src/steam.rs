use crate::{db::Database, metadata::normalized_title};
use serde::Serialize;
use std::{
    collections::{hash_map::Entry, HashMap, HashSet},
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
};
use steam_vdf_parser::{parse_appinfo, parse_text, Value, Vdf};
use steamlocate::{app::StateFlag, Library};
use walkdir::WalkDir;

const COMMON_REDISTRIBUTABLES: u32 = 228980;
const MAX_APPINFO_BYTES: usize = 32 * 1024 * 1024;

#[derive(Serialize)]
pub(crate) struct SteamGame {
    steam_app_id: u32,
    title: String,
    install_dir: PathBuf,
    exe_path: Option<PathBuf>,
}

pub(crate) fn scan(database: &Database) -> Result<Vec<SteamGame>, String> {
    let default = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join("Steam");
    let roots = steamlocate::locate_all()
        .unwrap_or_default()
        .into_iter()
        .map(|install| install.path().to_owned())
        .chain(std::iter::once(default));
    scan_roots(database.steam_associations()?, roots)
}

fn scan_roots(
    existing: Vec<(Option<i64>, String)>,
    roots: impl IntoIterator<Item = PathBuf>,
) -> Result<Vec<SteamGame>, String> {
    let linked: HashSet<_> = existing
        .iter()
        .filter(|(_, path)| !path.is_empty())
        .filter_map(|(id, _)| *id)
        .collect();
    let executables: Vec<_> = existing
        .iter()
        .map(|(_, path)| path_key(Path::new(path)))
        .collect();
    let mut seen_roots = HashSet::new();
    let mut seen_libraries = HashSet::new();
    let mut discovered: HashMap<u32, SteamGame> = HashMap::new();
    let mut readable_library = false;
    let mut library_error = None;
    for root in roots {
        if !seen_roots.insert(path_key(&root)) {
            continue;
        }
        let paths = library_paths(&root);
        let info_bytes = appinfo_bytes(&root);
        let appinfo = info_bytes
            .as_deref()
            .and_then(|bytes| std::panic::catch_unwind(|| parse_appinfo(bytes)).ok()?.ok());
        for path in paths {
            if !path.join("steamapps").is_dir() || !seen_libraries.insert(path_key(&path)) {
                continue;
            }
            let library = match Library::from_dir(&path) {
                Ok(library) => library,
                Err(error) => {
                    library_error = Some(error.to_string());
                    continue;
                }
            };
            readable_library = true;
            for app in library.apps().filter_map(Result::ok) {
                if app.app_id == COMMON_REDISTRIBUTABLES
                    || linked.contains(&i64::from(app.app_id))
                    || app.state_flags.is_some_and(|flags| {
                        flags.flags().any(|flag| flag == StateFlag::Uninstalled)
                    })
                {
                    continue;
                }
                // installdir is a directory name relative to steamapps/common.
                let mut components = Path::new(&app.install_dir).components();
                if !matches!(components.next(), Some(Component::Normal(_)))
                    || components.next().is_some()
                {
                    continue;
                }
                let install_dir = library.resolve_app_dir(&app);
                let prefix = format!("{}\\", path_key(&install_dir).trim_end_matches('\\'));
                if !install_dir.is_dir() || executables.iter().any(|path| path.starts_with(&prefix))
                {
                    continue;
                }
                let title = app
                    .name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| app.install_dir.clone());
                let info = appinfo_entry(appinfo.as_ref(), app.app_id);
                if info
                    .and_then(|entry| entry.get_str(&["common", "type"]))
                    .is_some_and(|kind| {
                        !["game", "demo", "beta", "mod"]
                            .iter()
                            .any(|value| kind.eq_ignore_ascii_case(value))
                    })
                {
                    continue;
                }
                let exe_path = info
                    .and_then(|entry| launch_executable(entry, &install_dir))
                    .or_else(|| guess_executable(&install_dir, &title, &app.install_dir));
                let candidate = SteamGame {
                    steam_app_id: app.app_id,
                    title,
                    install_dir,
                    exe_path,
                };
                match discovered.entry(app.app_id) {
                    Entry::Vacant(entry) => {
                        entry.insert(candidate);
                    }
                    Entry::Occupied(mut entry)
                        if entry.get().exe_path.is_none() && candidate.exe_path.is_some() =>
                    {
                        entry.insert(candidate);
                    }
                    Entry::Occupied(_) => {}
                }
            }
        }
    }
    if let Some(error) = library_error.filter(|_| !readable_library) {
        return Err(format!("Could not read the Steam library. {error}"));
    }
    let mut games: Vec<_> = discovered.into_values().collect();
    games.sort_by_cached_key(|game| (game.title.to_lowercase(), game.steam_app_id));
    Ok(games)
}

fn library_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_owned()];
    if let Ok(content) = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        if let Ok(doc) = parse_text(content.trim_start_matches('\u{feff}')) {
            if let Some(libraries) = doc.as_obj() {
                paths.extend(
                    libraries
                        .iter()
                        .filter(|(index, _)| index.parse::<u32>().is_ok())
                        .filter_map(|(_, entry)| {
                            entry.as_str().or_else(|| entry.get_str(&["path"]))
                        })
                        .map(PathBuf::from)
                        .filter(|path| path.is_absolute()),
                );
            }
        }
    }
    paths
}

fn appinfo_bytes(root: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(root.join("appcache/appinfo.vdf"))
        .ok()?
        .take((MAX_APPINFO_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_APPINFO_BYTES).then_some(bytes)
}

fn appinfo_entry<'a, 'text>(info: Option<&'a Vdf<'text>>, app_id: u32) -> Option<&'a Value<'text>> {
    let entry = info?.get(&app_id.to_string())?;
    Some(entry.get("appinfo").unwrap_or(entry))
}

fn launch_executable(info: &Value<'_>, install_dir: &Path) -> Option<PathBuf> {
    info.get_obj(&["config", "launch"])?
        .iter()
        .filter_map(|(index, launch)| {
            if launch.get_str(&["config", "oslist"]).is_some_and(|os| {
                !os.split(',')
                    .any(|name| name.trim().eq_ignore_ascii_case("windows"))
            }) {
                return None;
            }
            let relative = Path::new(launch.get_str(&["executable"])?);
            if !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
                || !is_executable(relative)
            {
                return None;
            }
            let path = install_dir.join(relative);
            path.is_file()
                .then(|| (index.parse::<u32>().unwrap_or(u32::MAX), path))
        })
        .min_by_key(|(index, _)| *index)
        .map(|(_, path)| path)
}

fn guess_executable(install_dir: &Path, title: &str, folder: &str) -> Option<PathBuf> {
    let names = [normalized_title(title), normalized_title(folder)];
    let mut candidates = WalkDir::new(install_dir)
        .max_depth(5)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !is_support_name(&entry.file_name().to_string_lossy())
        })
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_executable(entry.path()))
        .map(|entry| entry.into_path());
    let first = candidates.next()?;
    let mut count = 0;
    let mut matches = Vec::new();
    for path in std::iter::once(first.clone()).chain(candidates) {
        count += 1;
        let name = path.file_stem()?.to_string_lossy();
        let name = normalized_title(&name);
        if names
            .iter()
            .any(|target| !target.is_empty() && *target == name)
        {
            matches.push(path);
        }
    }
    if matches.len() == 1 {
        matches.pop()
    } else {
        (count == 1).then_some(first)
    }
}

fn is_support_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "redist",
        "directx",
        "vcredist",
        "crash",
        "unins",
        "setup",
        "easyanticheat",
        "battleye",
        "installscript",
        "unitycrashhandler",
    ]
    .iter()
    .any(|word| name.contains(word))
}

fn is_executable(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && path
            .file_name()
            .is_some_and(|name| !is_support_name(&name.to_string_lossy()))
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(root: &Path, id: u32, title: &str, executables: &[&str]) -> PathBuf {
        let steamapps = root.join("steamapps");
        let game = steamapps.join("common").join(title);
        fs::create_dir_all(&game).unwrap();
        fs::write(
            steamapps.join(format!("appmanifest_{id}.acf")),
            format!(r#""AppState" {{ "appid" "{id}" "name" "{title}" "installdir" "{title}" "StateFlags" "4" }}"#),
        ).unwrap();
        for executable in executables {
            fs::write(game.join(executable), []).unwrap();
        }
        game
    }

    #[test]
    fn scans_secondary_libraries_and_excludes_games_already_tracked() {
        let directory = tempfile::tempdir().unwrap();
        let primary = directory.path().join("Steam");
        let secondary = directory.path().join("Second Library");
        let first = install(&primary, 10, "Primary Game", &["Primary Game.exe"]);
        let second = install(
            &secondary,
            20,
            "Secondary Game",
            &["Secondary Game.exe", "Setup.exe"],
        );
        install(&secondary, 30, "Ambiguous Game", &["one.exe", "two.exe"]);
        let secondary_vdf = secondary.to_string_lossy().replace('\\', "\\\\");
        fs::write(
            primary.join("steamapps/libraryfolders.vdf"),
            format!(r#""libraryfolders" {{ "1" {{ "path" "{secondary_vdf}" }} }}"#),
        )
        .unwrap();

        let games = scan_roots(
            vec![(None, path_key(&first.join("Primary Game.exe")))],
            [primary.clone()],
        )
        .unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].steam_app_id, 30);
        assert_eq!(games[0].exe_path, None);
        assert_eq!(games[1].exe_path, Some(second.join("Secondary Game.exe")));

        let games = scan_roots(
            vec![
                (Some(20), path_key(&second.join("Secondary Game.exe"))),
                (Some(30), String::new()),
            ],
            [primary],
        )
        .unwrap();
        assert_eq!(games.len(), 2);
        assert!(games.iter().any(|g| g.steam_app_id == 10));
        assert!(games.iter().any(|g| g.steam_app_id == 30));
    }
}
