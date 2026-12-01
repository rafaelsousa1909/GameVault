use crate::metadata::{detect_image_extension, normalized_title, save_artwork};
use std::{
    collections::HashMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

const TROPUSR_MAGIC: u32 = 0x818F_54AD;
const PS3_RTC_UNIX_OFFSET_SECS: u64 = 62_135_596_800;
const MIN_VALID_UNIX_SECS: u64 = 1_160_000_000; // ~2006
const MAX_VALID_UNIX_SECS: u64 = 4_102_444_800; // 2100
const MAX_TROP_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct Rpcs3Trophy {
    pub id: u32,
    pub title: String,
    pub description: Option<String>,
    pub grade: Option<String>,
    pub icon_file: Option<PathBuf>,
    pub unlocked: bool,
    pub unlock_epoch: Option<i64>,
}

#[derive(Debug)]
struct TropConf {
    title_name: String,
    entries: Vec<TropConfEntry>,
}

#[derive(Debug)]
struct TropConfEntry {
    id: u32,
    title: String,
    description: Option<String>,
    grade: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TropUsrState {
    pub unlocked: bool,
    pub unlock_epoch: Option<i64>,
}

pub(crate) fn is_rpcs3_configured(exe_path: Option<&str>, launch_args: Option<&str>) -> bool {
    if exe_path.is_some_and(|path| {
        Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.to_ascii_lowercase().contains("rpcs3"))
    }) {
        return true;
    }
    launch_args.is_some_and(|args| {
        let lower = args.to_ascii_lowercase();
        lower.contains("eboot.bin") || lower.contains("ps3_game")
    })
}

pub(crate) fn scan_game_trophies(
    game_title: &str,
    exe_path: Option<&str>,
    launch_args: Option<&str>,
    custom_paths: &[String],
    icon_cache: &Path,
) -> Vec<Rpcs3Trophy> {
    let hint_npwr = launch_args.and_then(extract_npwr_from_launch_args);
    let trophy_dirs = candidate_trophy_roots(exe_path, custom_paths);
    if trophy_dirs.is_empty() {
        return Vec::new();
    }

    let target_norm = normalized_title(game_title);
    let mut best_folder: Option<(PathBuf, TropConf, HashMap<u32, TropUsrState>)> = None;

    for root in trophy_dirs {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let folder = entry.path();
            if !folder.is_dir() {
                continue;
            }
            let folder_name = entry.file_name().to_string_lossy().into_owned();
            let conf_path = folder.join("TROPCONF.SFM");
            let Some(conf_bytes) = read_bounded(&conf_path) else {
                continue;
            };
            let Some(conf) = parse_tropconf(&conf_bytes) else {
                continue;
            };
            let matches_npwr = hint_npwr
                .as_deref()
                .is_some_and(|npwr| folder_name.eq_ignore_ascii_case(npwr));
            let matches_title =
                !target_norm.is_empty() && normalized_title(&conf.title_name) == target_norm;
            if !matches_npwr && !matches_title {
                continue;
            }
            let usr_states = read_bounded(&folder.join("TROPUSR.DAT"))
                .and_then(|bytes| parse_tropusr(&bytes).ok())
                .unwrap_or_default();
            let unlocked_count = usr_states.values().filter(|s| s.unlocked).count();
            let replace = match &best_folder {
                None => true,
                Some((_, _, prev_states)) => {
                    matches_npwr
                        || unlocked_count > prev_states.values().filter(|s| s.unlocked).count()
                }
            };
            if replace {
                best_folder = Some((folder, conf, usr_states));
            }
        }
    }

    let Some((folder, conf, states)) = best_folder else {
        return Vec::new();
    };
    let folder_tag: String = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rpcs3")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();

    conf.entries
        .into_iter()
        .map(|entry| {
            let state = states.get(&entry.id).copied();
            let raw_icon = folder.join(format!("TROP{:03}.PNG", entry.id));
            let cached_icon = cache_local_trophy_icon(&raw_icon, icon_cache, &folder_tag, entry.id);
            Rpcs3Trophy {
                id: entry.id,
                title: entry.title,
                description: entry.description,
                grade: entry.grade,
                icon_file: cached_icon,
                unlocked: state.is_some_and(|s| s.unlocked),
                unlock_epoch: state.and_then(|s| s.unlock_epoch),
            }
        })
        .collect()
}

fn cache_local_trophy_icon(
    source: &Path,
    cache_dir: &Path,
    folder_tag: &str,
    trophy_id: u32,
) -> Option<PathBuf> {
    let bytes = read_bounded(source)?;
    let ext = detect_image_extension(&bytes)?;
    let dest = cache_dir.join(format!("rpcs3_{folder_tag}_{trophy_id:03}.{ext}"));
    if dest.is_file() {
        return Some(dest);
    }
    save_artwork(&dest, &bytes).ok()?;
    Some(dest)
}

fn extract_npwr_from_launch_args(raw_args: &str) -> Option<String> {
    let parsed: Vec<String> = serde_json::from_str(raw_args).ok()?;
    for arg in parsed {
        let path = Path::new(&arg);
        let Some(ps3_game) = path.ancestors().find(|dir| {
            dir.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("PS3_GAME"))
        }) else {
            continue;
        };
        let tropdir = ps3_game.join("TROPDIR");
        let Ok(entries) = fs::read_dir(tropdir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.to_ascii_uppercase().starts_with("NPWR") {
                    return Some(name);
                }
            }
        }
    }
    None
}

fn candidate_trophy_roots(exe_path: Option<&str>, custom_paths: &[String]) -> Vec<PathBuf> {
    let mut base_roots = Vec::new();
    if let Some(exe) = exe_path.filter(|p| !p.is_empty()) {
        if let Some(parent) = Path::new(exe).parent() {
            base_roots.push(parent.to_path_buf());
        }
    }
    if let Some(appdata) = env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        base_roots.push(PathBuf::from(appdata).join("rpcs3"));
    }
    for custom in custom_paths {
        let path = Path::new(custom.trim());
        if path.is_absolute() {
            base_roots.push(path.to_path_buf());
        }
    }

    let mut trophy_roots = Vec::new();
    for base in base_roots {
        if base
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("trophy"))
            && base.is_dir()
        {
            trophy_roots.push(base.clone());
        }
        let direct_trophy = base.join("trophy");
        if direct_trophy.is_dir() {
            trophy_roots.push(direct_trophy);
        }
        for home_dir in [base.join("dev_hdd0").join("home"), base.join("home")] {
            let Ok(users) = fs::read_dir(home_dir) else {
                continue;
            };
            for user in users.flatten() {
                let user_trophy = user.path().join("trophy");
                if user_trophy.is_dir() {
                    trophy_roots.push(user_trophy);
                }
            }
        }
    }
    trophy_roots.sort();
    trophy_roots.dedup();
    trophy_roots
}

fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take((MAX_TROP_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_TROP_BYTES && !bytes.is_empty()).then_some(bytes)
}

fn parse_tropconf(bytes: &[u8]) -> Option<TropConf> {
    let text = String::from_utf8_lossy(bytes);
    let xml_start = text.find("<trophyconf").unwrap_or(0);
    let xml = &text[xml_start..];
    let title_name = extract_tag_text(xml, "title-name").unwrap_or_default();
    let mut entries = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<trophy ") {
        let after_open = &rest[pos + "<trophy ".len()..];
        let Some((attrs, body_and_more)) = after_open.split_once('>') else {
            break;
        };
        let Some((body, remaining)) = body_and_more.split_once("</trophy>") else {
            break;
        };
        rest = remaining;
        let Some(id_str) = extract_xml_attr(attrs, "id") else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };
        let grade = extract_xml_attr(attrs, "ttype").and_then(|ttype| match ttype.trim() {
            "P" | "p" => Some("Platinum".into()),
            "G" | "g" => Some("Gold".into()),
            "S" | "s" => Some("Silver".into()),
            "B" | "b" => Some("Bronze".into()),
            _ => None,
        });
        let Some(name) = extract_tag_text(body, "name").filter(|s| !s.is_empty()) else {
            continue;
        };
        let description = extract_tag_text(body, "detail").filter(|s| !s.is_empty());
        entries.push(TropConfEntry {
            id,
            title: name,
            description,
            grade,
        });
    }
    (!entries.is_empty()).then_some(TropConf {
        title_name,
        entries,
    })
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let (_, after) = xml.split_once(&open)?;
    let (inner, _) = after.split_once(&close)?;
    let decoded = html_escape::decode_html_entities(inner.trim());
    Some(decoded.trim().to_owned())
}

fn extract_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("{name}=\"");
    let (_, after) = attrs.split_once(&pattern)?;
    let (val, _) = after.split_once('"')?;
    Some(val)
}

fn parse_tropusr(bytes: &[u8]) -> Result<HashMap<u32, TropUsrState>, String> {
    if bytes.len() < 0x30 {
        return Err("TROPUSR.DAT is truncated.".into());
    }
    let magic = read_be_u32(bytes, 0x00)?;
    if magic != TROPUSR_MAGIC {
        return Err("Unexpected TROPUSR.DAT magic header.".into());
    }
    let tables_count = read_be_u32(bytes, 0x08)? as usize;
    if tables_count > 64 {
        return Err("Unexpected TROPUSR.DAT table count.".into());
    }

    let mut states = HashMap::new();
    for index in 0..tables_count {
        let header_offset = 0x30 + index * 0x20;
        if header_offset + 0x20 > bytes.len() {
            break;
        }
        let table_type = read_be_u32(bytes, header_offset)?;
        let entries_size = read_be_u32(bytes, header_offset + 0x04)? as usize;
        let entries_count = read_be_u32(bytes, header_offset + 0x0C)? as usize;
        let table_offset = read_be_u64(bytes, header_offset + 0x10)? as usize;

        if table_type != 6 || entries_count > 1024 || table_offset >= bytes.len() {
            continue;
        }

        // RPCS3 TROPUSREntry6 has a 16-byte entry header + `entries_size` (0x60) payload = 0x70 bytes.
        let mut cursor = table_offset;
        for _ in 0..entries_count {
            if cursor + 0x30 > bytes.len() {
                break;
            }
            let entry_type = read_be_u32(bytes, cursor)?;
            let record_payload = read_be_u32(bytes, cursor + 0x04)? as usize;
            let stride = if entry_type == 6 && record_payload >= 0x20 {
                16 + record_payload
            } else if entries_size >= 0x30 {
                16 + entries_size
            } else {
                break;
            };
            if cursor + stride > bytes.len() {
                break;
            }
            let trophy_id = read_be_u32(bytes, cursor + 0x10)?;
            let trophy_state = read_be_u32(bytes, cursor + 0x14)?;
            let ts1 = read_be_u64(bytes, cursor + 0x20)?;
            let ts2 = read_be_u64(bytes, cursor + 0x28)?;
            let unlocked = trophy_state != 0;
            let unlock_epoch = if unlocked {
                decode_ps3_timestamp(ts1).or_else(|| decode_ps3_timestamp(ts2))
            } else {
                None
            };
            states.insert(
                trophy_id,
                TropUsrState {
                    unlocked,
                    unlock_epoch,
                },
            );
            cursor += stride;
        }
    }
    Ok(states)
}

fn decode_ps3_timestamp(raw: u64) -> Option<i64> {
    if raw == 0 || raw == u64::MAX {
        return None;
    }
    // PS3 / RPCS3 RTC microseconds since 0001-01-01T00:00:00Z
    let rtc_secs = raw / 1_000_000;
    if let Some(unix_secs) = rtc_secs.checked_sub(PS3_RTC_UNIX_OFFSET_SECS) {
        if (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&unix_secs) {
            return i64::try_from(unix_secs).ok();
        }
    }
    // Fallback if stored as Unix microseconds or Unix seconds
    if (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&rtc_secs) {
        return i64::try_from(rtc_secs).ok();
    }
    if (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&raw) {
        return i64::try_from(raw).ok();
    }
    None
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or("Unexpected end of TROPUSR.DAT.")?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_u64(bytes: &[u8], offset: usize) -> Result<u64, String> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or("Unexpected end of TROPUSR.DAT.")?;
    Ok(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tropconf_sfm_and_tropusr_dat_binary_entries() {
        let sfm = br#"<?xml version="1.0" encoding="utf-8"?>
<trophyconf version="1.1">
  <title-name>Uncharted: Drake&apos;s Fortune&#8482;</title-name>
  <trophy id="000" hidden="no" ttype="P">
    <name>Platinum</name>
    <detail>Earn all trophies</detail>
  </trophy>
  <trophy id="001" hidden="no" ttype="B">
    <name>First Treasure</name>
    <detail>Find one treasure</detail>
  </trophy>
</trophyconf>"#;
        let conf = parse_tropconf(sfm).unwrap();
        assert_eq!(conf.title_name, "Uncharted: Drake's Fortune™");
        assert_eq!(conf.entries.len(), 2);
        assert_eq!(conf.entries[0].grade.as_deref(), Some("Platinum"));
        assert_eq!(conf.entries[1].title, "First Treasure");
        assert_eq!(conf.entries[1].grade.as_deref(), Some("Bronze"));

        // Construct a valid big-endian RPCS3 TROPUSR.DAT fixture with 2 Type-6 entries (0 locked, 1 unlocked).
        let mut dat = vec![0u8; 0x30 + 0x20 + 2 * 0x70];
        dat[0x00..0x04].copy_from_slice(&TROPUSR_MAGIC.to_be_bytes());
        dat[0x08..0x0C].copy_from_slice(&1u32.to_be_bytes()); // 1 table

        // Table header at 0x30
        dat[0x30..0x34].copy_from_slice(&6u32.to_be_bytes()); // type = 6
        dat[0x34..0x38].copy_from_slice(&0x60u32.to_be_bytes()); // entries_size = 0x60
        dat[0x38..0x3C].copy_from_slice(&1u32.to_be_bytes());
        dat[0x3C..0x40].copy_from_slice(&2u32.to_be_bytes()); // 2 entries
        dat[0x40..0x48].copy_from_slice(&0x50u64.to_be_bytes()); // offset = 0x50

        // Entry 0 (locked) at 0x50
        dat[0x50..0x54].copy_from_slice(&6u32.to_be_bytes());
        dat[0x54..0x58].copy_from_slice(&0x60u32.to_be_bytes());
        dat[0x60..0x64].copy_from_slice(&0u32.to_be_bytes()); // trophy_id = 0
        dat[0x64..0x68].copy_from_slice(&0u32.to_be_bytes()); // locked

        // Entry 1 (unlocked) at 0xC0
        let rtc_us = (PS3_RTC_UNIX_OFFSET_SECS + 1_700_000_000) * 1_000_000;
        dat[0xC0..0xC4].copy_from_slice(&6u32.to_be_bytes());
        dat[0xC4..0xC8].copy_from_slice(&0x60u32.to_be_bytes());
        dat[0xD0..0xD4].copy_from_slice(&1u32.to_be_bytes()); // trophy_id = 1
        dat[0xD4..0xD8].copy_from_slice(&1u32.to_be_bytes()); // unlocked
        dat[0xE0..0xE8].copy_from_slice(&rtc_us.to_be_bytes());

        let states = parse_tropusr(&dat).unwrap();
        assert!(!states[&0].unlocked);
        assert!(states[&1].unlocked);
        assert_eq!(states[&1].unlock_epoch, Some(1_700_000_000));
    }
}
