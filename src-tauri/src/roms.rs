use serde::Deserialize;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Clone, Copy, Deserialize)]
pub(crate) enum Emulator {
    #[serde(rename = "PCSX2")]
    Pcsx2,
    #[serde(rename = "RPCS3")]
    Rpcs3,
    Dolphin,
    Ryujinx,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_each_preset_and_keeps_paths_as_single_arguments() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("emulator.exe");
        fs::write(&executable, []).unwrap();
        for (preset, name, title, first_argument) in [
            (
                Emulator::Pcsx2,
                "PS2_Title (Europe).chd",
                "PS2 Title",
                Some("-batch"),
            ),
            (
                Emulator::Rpcs3,
                "BLES01815-[PS3 Title]/PS3_GAME/USRDIR/EBOOT.BIN",
                "PS3 Title",
                Some("--no-gui"),
            ),
            (Emulator::Dolphin, "Wii Game.rvz", "Wii Game", Some("-b")),
            (Emulator::Ryujinx, "Switch Title.nsp", "Switch Title", None),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let image = folder.path().join(name);
            fs::create_dir_all(image.parent().unwrap()).unwrap();
            fs::write(&image, []).unwrap();
            fs::write(folder.path().join("Ignored.txt"), []).unwrap();
            let games = scan(preset, &executable, folder.path()).unwrap();
            assert_eq!(games.len(), 1);
            assert_eq!(games[0].title, title);
            assert_eq!(games[0].args.last().map(Path::new), Some(image.as_path()));
            if let Some(first) = first_argument {
                assert_eq!(games[0].args[0], first);
            } else {
                assert_eq!(games[0].args.len(), 1);
            }
        }
    }
}

pub(crate) struct Rom {
    pub title: String,
    pub args: Vec<String>,
}

pub(crate) fn scan(
    emulator: Emulator,
    executable: &Path,
    folder: &Path,
) -> Result<Vec<Rom>, String> {
    if !executable.is_absolute()
        || !executable.is_file()
        || !executable
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        || !folder.is_absolute()
        || !folder.is_dir()
    {
        return Err("Select an emulator executable and an existing ROM folder.".into());
    }
    let mut files = Vec::<PathBuf>::new();
    for entry in WalkDir::new(folder).follow_links(false) {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let supported = match emulator {
            Emulator::Pcsx2 => matches!(ext.as_str(), "iso" | "bin" | "chd"),
            Emulator::Rpcs3 => entry.file_name().eq_ignore_ascii_case("EBOOT.BIN"),
            Emulator::Dolphin => matches!(ext.as_str(), "iso" | "rvz" | "wbfs"),
            Emulator::Ryujinx => matches!(ext.as_str(), "nsp" | "xci"),
        };
        if supported {
            files.push(entry.into_path());
        }
    }
    files.sort();
    Ok(files
        .into_iter()
        .filter_map(|path| {
            let title_path = if matches!(emulator, Emulator::Rpcs3) {
                path.ancestors()
                    .skip(1)
                    .find(|dir| {
                        dir.file_name()
                            .is_some_and(|name| name.eq_ignore_ascii_case("PS3_GAME"))
                    })
                    .and_then(Path::parent)
                    .unwrap_or_else(|| path.parent().unwrap_or(&path))
                    .file_name()?
            } else {
                path.file_stem()?
            };
            let raw = title_path.to_str()?;
            let raw = if matches!(emulator, Emulator::Rpcs3) {
                raw.split_once('[')
                    .and_then(|(prefix, suffix)| {
                        let code = prefix.trim_end_matches([' ', '-']);
                        let code = code.as_bytes();
                        (code.len() == 9
                            && code[..4].iter().all(u8::is_ascii_uppercase)
                            && code[4..].iter().all(u8::is_ascii_digit))
                        .then(|| suffix.split(']').next().unwrap_or(suffix))
                    })
                    .unwrap_or(raw)
            } else {
                raw
            };
            let base = raw
                .split(['(', '['])
                .next()
                .unwrap_or(raw)
                .replace('_', " ");
            let cleaned = base.split_whitespace().collect::<Vec<_>>().join(" ");
            let title = if cleaned.is_empty() {
                raw.to_owned()
            } else {
                cleaned
            };
            let mut args = match emulator {
                Emulator::Pcsx2 => vec!["-batch".into(), "--".into()],
                Emulator::Rpcs3 => vec!["--no-gui".into()],
                Emulator::Dolphin => vec!["-b".into(), "-e".into()],
                Emulator::Ryujinx => Vec::new(),
            };
            args.push(path.to_str()?.to_owned());
            Some(Rom { title, args })
        })
        .collect())
}
