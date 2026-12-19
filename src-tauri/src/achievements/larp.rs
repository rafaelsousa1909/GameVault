use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const MAX_FILE_BYTES: usize = 512 * 1024;
const MAX_CONFIG_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LarpAchievement {
    pub title_id: String,
    pub id: u32,
    pub percent: u8,
    pub unlocked: bool,
    pub unlock_epoch: Option<i64>,
}

/// Returns true when the game's executable or launch arguments point to a LarpCity
/// launcher/binary or an Xbox Series (Scarlett / GDK) dump.
pub(crate) fn is_larp_or_xbox_build(exe_path: Option<&str>, launch_args: Option<&str>) -> bool {
    if let Some(exe) = exe_path {
        let path = Path::new(exe);
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.contains("larp")
                || lower.contains("vodka")
                || lower.contains("victory")
                || lower.contains("bogdy")
                || lower.contains("scarlett")
                || lower == "series-x.cmd"
                || lower == "series-s.cmd"
                || lower == "jugar.cmd"
            {
                return true;
            }
        }
        if let Some(dir) = path.parent() {
            if dir.join("MicrosoftGame.Config").is_file()
                || dir.join("game-dir.txt").is_file()
                || dir.join("game-folder.txt").is_file()
                || dir.join("play.txt").is_file()
                || dir.join("larp.exe").is_file()
                || dir.join("larp-xess.exe").is_file()
                || dir.join("vodka.exe").is_file()
                || dir.join("vodka-launcher.exe").is_file()
                || dir.join("victory-amd.exe").is_file()
                || dir.join("bogdy.exe").is_file()
            {
                return true;
            }
            if let Some(parent) = dir.parent() {
                if (parent.join("game-dir.txt").is_file()
                    || parent.join("game-folder.txt").is_file())
                    && (dir.join("larp.exe").is_file()
                        || dir.join("larp-xess.exe").is_file()
                        || dir.join("vodka.exe").is_file()
                        || dir.join("victory-amd.exe").is_file()
                        || dir.join("bogdy.exe").is_file())
                {
                    return true;
                }
            }
        }
    }

    if let Some(args) = launch_args {
        let lower = args.to_ascii_lowercase();
        if lower.contains("larp")
            || lower.contains("vodka")
            || lower.contains("victory")
            || lower.contains("bogdy")
            || lower.contains("game_scarlett")
            || lower.contains("microsoftgame.config")
            || lower.contains("series-x.cmd")
            || lower.contains("series-s.cmd")
            || lower.contains("jugar.cmd")
        {
            return true;
        }
    }

    false
}

/// Finds a local widescreen HD splash image (`SplashScreenImage` from `MicrosoftGame.Config`,
/// e.g. `xbs_splash.png`) for a local Xbox / LarpCity game build.
pub(crate) fn find_local_banner_image(
    exe_path: Option<&str>,
    launch_args: Option<&str>,
) -> Option<PathBuf> {
    let dir = find_xbox_game_dir(exe_path, launch_args)?;
    let config = dir.join("MicrosoftGame.Config");
    let mut candidates = Vec::new();
    if let Ok(meta) = fs::metadata(&config) {
        if meta.is_file() && meta.len() as usize <= MAX_CONFIG_BYTES {
            if let Ok(xml) = fs::read_to_string(&config) {
                if let Some(name) = parse_splash_image_from_config(&xml) {
                    candidates.push(name);
                }
            }
        }
    }
    candidates.push("xbs_splash.png".to_owned());

    for name in candidates {
        if name.contains("..") || name.contains('/') || name.contains('\\') {
            continue;
        }
        let path = dir.join(&name);
        if let Ok(meta) = fs::metadata(&path) {
            if meta.is_file() && meta.len() > 0 && meta.len() <= 20 * 1024 * 1024 {
                return Some(path);
            }
        }
    }
    None
}

fn find_xbox_game_dir(exe_path: Option<&str>, launch_args: Option<&str>) -> Option<PathBuf> {
    if let Some(exe) = exe_path {
        let path = Path::new(exe);
        if let Some(dir) = path.parent() {
            if dir.join("MicrosoftGame.Config").is_file() {
                return Some(dir.to_path_buf());
            }
            for candidate in [Some(dir), dir.parent()] {
                if let Some(base) = candidate {
                    for pointer in ["game-dir.txt", "game-folder.txt", "play.txt"] {
                        let game_dir_file = base.join(pointer);
                        if let Some(raw_target) = read_trimmed_line(&game_dir_file) {
                            let resolved = PathBuf::from(&raw_target);
                            let dir_candidate = if resolved.is_dir() {
                                Some(resolved.as_path())
                            } else {
                                resolved.parent()
                            };
                            if let Some(game_dir) = dir_candidate {
                                if game_dir.join("MicrosoftGame.Config").is_file() {
                                    return Some(game_dir.to_path_buf());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(args) = launch_args {
        for token in args.split_whitespace() {
            let trimmed = token.trim_matches('"');
            let candidate = Path::new(trimmed);
            let dir = if candidate.is_dir() {
                Some(candidate)
            } else {
                candidate.parent()
            };
            if let Some(dir) = dir {
                if dir.join("MicrosoftGame.Config").is_file() {
                    return Some(dir.to_path_buf());
                }
            }
        }
    }
    None
}

pub(crate) fn parse_splash_image_from_config(xml: &str) -> Option<String> {
    let needle = "SplashScreenImage=\"";
    let start = xml.find(needle)? + needle.len();
    let rest = xml.get(start..)?;
    let end = rest.find('"')?;
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Extracts the 8-character uppercase hex `<TitleId>` from `MicrosoftGame.Config`
/// beside the executable, or by following LarpCity's `game-dir.txt`.
pub(crate) fn extract_title_id(exe_path: Option<&str>, launch_args: Option<&str>) -> Option<String> {
    if let Some(dir) = find_xbox_game_dir(exe_path, launch_args) {
        if let Some(id) = read_title_id_in_dir(&dir) {
            return Some(id);
        }
    }
    None
}

/// Returns candidate LarpCity `data` directories (each containing `<TITLE_ID>/achievements.txt`).
pub(crate) fn candidate_data_roots(
    exe_path: Option<&str>,
    custom_paths: &[String],
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_if_dir = |path: PathBuf| {
        if path.is_dir() && !roots.contains(&path) {
            roots.push(path);
        }
    };

    if let Some(exe) = exe_path {
        let path = Path::new(exe);
        if let Some(dir) = path.parent() {
            push_if_dir(dir.join("data"));
            if let Some(parent) = dir.parent() {
                push_if_dir(parent.join("data"));
            }
        }
    }

    for custom in custom_paths {
        let trimmed = custom.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if !path.is_dir() {
            continue;
        }
        if path.join("achievements.txt").is_file() || path.join("settings.ini").is_file() {
            if let Some(parent) = path.parent() {
                push_if_dir(parent.to_path_buf());
            }
        }
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("data"))
        {
            push_if_dir(path.clone());
        }
        push_if_dir(path.join("data"));
        push_if_dir(path.join("Larp").join("data"));
        if let Some(parent) = path.parent() {
            push_if_dir(parent.join("data"));
        }
    }

    // Standard VODKA / LarpCity user data directories.
    if let Some(roaming) = env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        push_if_dir(PathBuf::from(roaming).join("app.vglalala.vodka-rdna").join("data"));
    }
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        push_if_dir(PathBuf::from(&local).join("larp").join("data"));
        push_if_dir(PathBuf::from(local).join("VIctoryBogdy").join("data"));
    }
    push_if_dir(PathBuf::from(r"F:\UserData\vodka-rdna-launcher\data"));

    // Shallow scan of %USERPROFILE%\Downloads\larp*, vodka*, and victory* for standard zip extractions.
    if let Some(home) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        let downloads = PathBuf::from(home).join("Downloads");
        if let Ok(entries) = fs::read_dir(&downloads) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !name.contains("larp")
                    && !name.contains("vodka")
                    && !name.contains("victory")
                    && !name.contains("bogdy")
                {
                    continue;
                }
                let folder = entry.path();
                if !folder.is_dir() {
                    continue;
                }
                push_if_dir(folder.join("Larp").join("data"));
                push_if_dir(folder.join("data"));
            }
        }
    }

    roots
}

/// Scans LarpCity `data\<TitleId>\achievements.txt` for a game.
pub(crate) fn scan_game_achievements(
    exe_path: Option<&str>,
    launch_args: Option<&str>,
    custom_paths: &[String],
) -> Vec<LarpAchievement> {
    let roots = candidate_data_roots(exe_path, custom_paths);
    if roots.is_empty() {
        return Vec::new();
    }
    let title_id = extract_title_id(exe_path, launch_args)
        .or_else(|| find_single_title_id_in_roots(&roots));
    let Some(title_id) = title_id else {
        return Vec::new();
    };

    let mut merged: BTreeMap<u32, (u8, Option<i64>)> = BTreeMap::new();
    for root in roots {
        let file = root.join(&title_id).join("achievements.txt");
        if !file.is_file() {
            continue;
        }
        let Ok(metadata) = fs::metadata(&file) else {
            continue;
        };
        if metadata.len() as usize > MAX_FILE_BYTES {
            continue;
        }
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        let modified_epoch = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());

        for (id, percent) in parse_achievements_txt(&content) {
            let entry = merged.entry(id).or_insert((0, None));
            if percent > entry.0 {
                entry.0 = percent;
                if percent >= 100 {
                    entry.1 = modified_epoch;
                }
            } else if percent >= 100 && entry.1.is_none() {
                entry.1 = modified_epoch;
            }
        }
    }

    merged
        .into_iter()
        .map(|(id, (percent, unlock_epoch))| LarpAchievement {
            title_id: title_id.clone(),
            id,
            percent,
            unlocked: percent >= 100,
            unlock_epoch: if percent >= 100 { unlock_epoch } else { None },
        })
        .collect()
}

/// Parses LarpCity's `achievements.txt` format (`<id>\t<percent>` per line, `#` comments).
pub(crate) fn parse_achievements_txt(content: &str) -> BTreeMap<u32, u8> {
    let mut progress = BTreeMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(id_str) = parts.next() else {
            continue;
        };
        let Some(pct_str) = parts.next() else {
            continue;
        };
        if parts.next().is_some() {
            continue;
        }
        let Ok(id) = id_str.parse::<u32>() else {
            continue;
        };
        let Ok(percent) = pct_str.parse::<u8>() else {
            continue;
        };
        if percent > 100 {
            continue;
        }
        let slot = progress.entry(id).or_insert(0);
        if percent > *slot {
            *slot = percent;
        }
    }
    progress
}

fn read_title_id_in_dir(dir: &Path) -> Option<String> {
    let config = dir.join("MicrosoftGame.Config");
    let meta = fs::metadata(&config).ok()?;
    if !meta.is_file() || meta.len() as usize > MAX_CONFIG_BYTES {
        return None;
    }
    let text = fs::read_to_string(&config).ok()?;
    parse_title_id_from_config(&text)
}

pub(crate) fn parse_title_id_from_config(xml: &str) -> Option<String> {
    let open = "<TitleId>";
    let close = "</TitleId>";
    let start = xml.find(open)? + open.len();
    let rest = xml.get(start..)?;
    let end = rest.find(close)?;
    let raw = rest[..end].trim();
    if raw.len() == 8 && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(raw.to_ascii_uppercase())
    } else {
        None
    }
}

fn read_trimmed_line(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 8192 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let line = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim())
        .find(|l| !l.is_empty())?;
    Some(line.trim_matches('"').to_owned())
}

fn find_single_title_id_in_roots(roots: &[PathBuf]) -> Option<String> {
    let mut found = None;
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let folder = entry.path();
            if !folder.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() == 8
                && name.bytes().all(|b| b.is_ascii_hexdigit())
                && (folder.join("achievements.txt").is_file()
                    || folder.join("settings.ini").is_file())
            {
                let upper = name.to_ascii_uppercase();
                match &found {
                    None => found = Some(upper),
                    Some(prev) if prev == &upper => {}
                    Some(_) => return None,
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_larp_achievements_txt() {
        let input = "\
# larp achievement progress: <id>\\t<percent>, the highest the title reported
1\t100
2   45
2\t80
3\t101
bad line
4\t0
";
        let parsed = parse_achievements_txt(input);
        assert_eq!(parsed.get(&1), Some(&100));
        assert_eq!(parsed.get(&2), Some(&80));
        assert_eq!(parsed.get(&3), None);
        assert_eq!(parsed.get(&4), Some(&0));
        assert_eq!(parsed.len(), 3);
    }

    #[test]
    fn parses_title_id_from_microsoft_game_config() {
        let xml = "\u{feff}<Game configVersion=\"1\"><TitleId>7952987a</TitleId><ShellVisuals SplashScreenImage=\"xbs_splash.png\" /></Game>";
        assert_eq!(parse_title_id_from_config(xml).as_deref(), Some("7952987A"));
        assert_eq!(
            parse_splash_image_from_config(xml).as_deref(),
            Some("xbs_splash.png")
        );
    }

    #[test]
    fn strips_utf8_bom_when_reading_game_dir_txt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("game-dir.txt");
        fs::write(&file, "\u{feff}C:\\Games\\GTA6\r\n").unwrap();
        assert_eq!(read_trimmed_line(&file).as_deref(), Some("C:\\Games\\GTA6"));
    }

    #[test]
    fn detects_larp_and_scarlett_executables() {
        assert!(is_larp_or_xbox_build(
            Some(r"C:\Larp\bin\larp-xess.exe"),
            None
        ));
        assert!(is_larp_or_xbox_build(
            Some(r"C:\Games\GTA6\game_scarlett_master.exe"),
            None
        ));
        assert!(is_larp_or_xbox_build(
            Some(r"C:\Larp\series-x.cmd"),
            None
        ));
        assert!(is_larp_or_xbox_build(
            Some(r"C:\Vodka\vodka.exe"),
            None
        ));
        assert!(!is_larp_or_xbox_build(
            Some(r"C:\Games\HollowKnight\hollow_knight.exe"),
            None
        ));
    }
}
