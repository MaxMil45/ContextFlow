//! Which browser profile a window belongs to.
//!
//! A browser opens a window in a profile when started with
//! `--profile-directory=<folder>`: `Default`, `Profile 1`, ... The extension
//! can't say which folder it runs in. It does keep the id it sends us in its
//! own storage inside that profile's folder, as plain text in the log of the
//! storage database (`Local Extension Settings/<extension id>/*.log`). So the
//! folder is found by looking for that id in each profile's copy.
//!
//! Nothing is guessed: no match, or a match in two folders (a copied profile),
//! gives `None`, and the window is then opened in whatever profile the browser
//! picks, as before.

use std::path::{Path, PathBuf};

/// Storage files larger than this are not read (the id is written once, early).
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound on any single decompressed LevelDB block or reassembled WAL record.
const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
const LEVELDB_TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;
const LEVELDB_WAL_BLOCK_SIZE: usize = 32_768;

/// The browser's folder of profile folders (`User Data`), if it is installed.
pub fn user_data_dir(browser: &str) -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let rest = match browser {
        "chrome" => r"Google\Chrome\User Data",
        "msedge" => r"Microsoft\Edge\User Data",
        _ => return None,
    };
    let dir = PathBuf::from(local).join(rest);
    dir.is_dir().then_some(dir)
}

/// Whether `name` is a profile folder the browsers create: `Default`, or
/// `Profile` and a number. Nothing else is ever put on a command line.
pub fn is_safe_folder(name: &str) -> bool {
    name == "Default"
        || name
            .strip_prefix("Profile ")
            .is_some_and(|n| is_number(n) && n.len() <= 4)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn read_varint64(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut out = 0u64;
    let mut shift = 0u32;
    while *pos < buf.len() && shift < 64 {
        let b = buf[*pos];
        *pos += 1;
        out |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(out);
        }
        shift += 7;
    }
    None
}

/// Decompress a raw Snappy block (as used by LevelDB SSTables).
fn snappy_decompress(src: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    let expected = usize::try_from(read_varint64(src, &mut pos)?).ok()?;
    if expected > MAX_DECOMPRESSED_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(expected);
    while pos < src.len() {
        let tag = src[pos];
        pos += 1;
        match tag & 0x03 {
            0 => {
                // Literal
                let n = (tag >> 2) as usize;
                let len = if n < 60 {
                    n + 1
                } else {
                    let extra = n - 59; // 1..=4
                    if pos + extra > src.len() {
                        return None;
                    }
                    let mut v = 0usize;
                    for i in 0..extra {
                        v |= (src[pos + i] as usize) << (i * 8);
                    }
                    pos += extra;
                    v.checked_add(1)?
                };
                if pos.checked_add(len)? > src.len() || out.len().checked_add(len)? > expected {
                    return None;
                }
                out.extend_from_slice(&src[pos..pos + len]);
                pos += len;
            }
            kind => {
                let (len, offset) = match kind {
                    1 => {
                        if pos >= src.len() {
                            return None;
                        }
                        let len = (((tag >> 2) & 0x07) as usize) + 4;
                        let offset = (((tag >> 5) as usize) << 8) | (src[pos] as usize);
                        pos += 1;
                        (len, offset)
                    }
                    2 => {
                        if pos + 2 > src.len() {
                            return None;
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let offset = u16::from_le_bytes([src[pos], src[pos + 1]]) as usize;
                        pos += 2;
                        (len, offset)
                    }
                    3 => {
                        if pos + 4 > src.len() {
                            return None;
                        }
                        let len = ((tag >> 2) as usize) + 1;
                        let offset = usize::try_from(u32::from_le_bytes([
                            src[pos],
                            src[pos + 1],
                            src[pos + 2],
                            src[pos + 3],
                        ]))
                        .ok()?;
                        pos += 4;
                        (len, offset)
                    }
                    _ => unreachable!(),
                };
                if offset == 0 || offset > out.len() || out.len().checked_add(len)? > expected {
                    return None;
                }
                for _ in 0..len {
                    let b = out[out.len() - offset];
                    out.push(b);
                }
            }
        }
    }
    (out.len() == expected).then_some(out)
}

fn read_ldb_block(file: &[u8], offset: u64, size: u64) -> Option<Vec<u8>> {
    let start = usize::try_from(offset).ok()?;
    let len = usize::try_from(size).ok()?;
    let end = start.checked_add(len)?;
    // 5-byte trailer: [compression_type: u8, masked_crc32: u32].
    if end.checked_add(5)? > file.len() {
        return None;
    }
    let raw = &file[start..end];
    match file[end] {
        0 => Some(raw.to_vec()),
        1 => snappy_decompress(raw),
        _ => None,
    }
}

/// Search a LevelDB SSTable (`.ldb`), decompressing Snappy data blocks via its index block.
fn ldb_contains(file: &[u8], wanted: &[u8]) -> bool {
    if file.len() < 48 {
        return false;
    }
    let footer = &file[file.len() - 48..];
    let magic = u64::from_le_bytes(footer[40..48].try_into().unwrap());
    if magic != LEVELDB_TABLE_MAGIC {
        return false;
    }
    let mut fpos = 0usize;
    let Some(_meta_off) = read_varint64(footer, &mut fpos) else {
        return false;
    };
    let Some(_meta_size) = read_varint64(footer, &mut fpos) else {
        return false;
    };
    let Some(idx_off) = read_varint64(footer, &mut fpos) else {
        return false;
    };
    let Some(idx_size) = read_varint64(footer, &mut fpos) else {
        return false;
    };
    let Some(index_block) = read_ldb_block(file, idx_off, idx_size) else {
        return false;
    };
    if index_block.len() < 4 {
        return false;
    }
    let num_restarts =
        u32::from_le_bytes(index_block[index_block.len() - 4..].try_into().unwrap()) as usize;
    let Some(restarts_bytes) = num_restarts.checked_mul(4).and_then(|n| n.checked_add(4)) else {
        return false;
    };
    if restarts_bytes > index_block.len() {
        return false;
    }
    let entries_end = index_block.len() - restarts_bytes;
    let mut pos = 0usize;
    while pos < entries_end {
        let Some(_shared) = read_varint64(&index_block, &mut pos) else {
            break;
        };
        let Some(non_shared) =
            read_varint64(&index_block, &mut pos).and_then(|v| usize::try_from(v).ok())
        else {
            break;
        };
        let Some(val_len) =
            read_varint64(&index_block, &mut pos).and_then(|v| usize::try_from(v).ok())
        else {
            break;
        };
        let Some(val_start) = pos.checked_add(non_shared) else {
            break;
        };
        let Some(val_end) = val_start.checked_add(val_len) else {
            break;
        };
        if val_end > entries_end {
            break;
        }
        let mut hpos = 0usize;
        let val = &index_block[val_start..val_end];
        if let (Some(boff), Some(bsize)) =
            (read_varint64(val, &mut hpos), read_varint64(val, &mut hpos))
        {
            if let Some(block) = read_ldb_block(file, boff, bsize) {
                if contains_bytes(&block, wanted) {
                    return true;
                }
            }
        }
        pos = val_end;
    }
    false
}

/// Search a LevelDB WAL (`.log`), reassembling records split across 32 KiB block boundaries.
fn wal_contains(file: &[u8], wanted: &[u8]) -> bool {
    let mut frag = Vec::new();
    let mut in_frag = false;
    for block in file.chunks(LEVELDB_WAL_BLOCK_SIZE) {
        let mut pos = 0usize;
        while pos + 7 <= block.len() {
            let len = u16::from_le_bytes([block[pos + 4], block[pos + 5]]) as usize;
            let rec_type = block[pos + 6];
            if rec_type == 0 || pos + 7 + len > block.len() {
                break;
            }
            let payload = &block[pos + 7..pos + 7 + len];
            pos += 7 + len;
            match rec_type {
                1 => {
                    in_frag = false;
                    frag.clear();
                    if contains_bytes(payload, wanted) {
                        return true;
                    }
                }
                2 => {
                    frag.clear();
                    if payload.len() <= MAX_DECOMPRESSED_BYTES {
                        frag.extend_from_slice(payload);
                        in_frag = true;
                    } else {
                        in_frag = false;
                    }
                }
                3 if in_frag => {
                    if frag.len() + payload.len() <= MAX_DECOMPRESSED_BYTES {
                        frag.extend_from_slice(payload);
                    } else {
                        in_frag = false;
                        frag.clear();
                    }
                }
                4 if in_frag => {
                    in_frag = false;
                    if frag.len() + payload.len() <= MAX_DECOMPRESSED_BYTES {
                        frag.extend_from_slice(payload);
                        if contains_bytes(&frag, wanted) {
                            return true;
                        }
                    }
                    frag.clear();
                }
                _ => {
                    in_frag = false;
                    frag.clear();
                }
            }
        }
    }
    false
}

/// Whether any storage file of `folder` holds `profile_id` (as text, inside a
/// LevelDB WAL record, or inside a Snappy-compressed `.ldb` SSTable block).
fn holds_id(folder: &Path, extension_id: &str, profile_id: &str) -> bool {
    let storage = folder.join("Local Extension Settings").join(extension_id);
    let Ok(files) = std::fs::read_dir(storage) else {
        return false;
    };
    let wanted = profile_id.as_bytes();
    files.flatten().any(|f| {
        let name = f.file_name().to_string_lossy().to_lowercase();
        let is_log = name.ends_with(".log");
        let is_ldb = name.ends_with(".ldb");
        if !(is_log || is_ldb) {
            return false;
        }
        if f.metadata().map_or(true, |m| m.len() > MAX_FILE_BYTES) {
            return false;
        }
        let Ok(bytes) = std::fs::read(f.path()) else {
            return false;
        };
        if contains_bytes(&bytes, wanted) {
            return true;
        }
        if is_ldb {
            ldb_contains(&bytes, wanted)
        } else {
            wal_contains(&bytes, wanted)
        }
    })
}

/// The profile folder (`Profile 2`) whose extension storage holds
/// `profile_id`, or `None` when none or more than one does.
///
/// `user_data` is the browser's `User Data` folder. Only the folders a browser
/// names profiles with (`Default`, `Profile <n>`) are looked at, and only a
/// safe name is returned.
pub fn profile_folder(user_data: &Path, extension_id: &str, profile_id: &str) -> Option<String> {
    if profile_id.is_empty() {
        return None;
    }
    let mut found: Vec<String> = std::fs::read_dir(user_data)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_safe_folder(n))
        .filter(|n| holds_id(&user_data.join(n), extension_id, profile_id))
        .collect();
    (found.len() == 1).then(|| found.remove(0))
}

/// The profile folder in the taskbar id a browser gives its windows
/// (`Chrome.UserData.Profile2` is `Profile 2`; just `Chrome` is `Default`).
/// `None` for a web app's own window, or an id that isn't of this form.
pub fn folder_of_app_id(browser: &str, app_id: &str) -> Option<String> {
    let base = match browser {
        "chrome" => "Chrome",
        "msedge" => "MSEdge",
        _ => return None,
    };
    let rest = app_id.strip_prefix(base)?;
    if rest.contains("_crx_") {
        return None;
    }
    let folder = match rest.rsplit_once(".UserData.") {
        // The browser leaves out the space.
        Some((_, name)) => match name.strip_prefix("Profile") {
            Some(n) => format!("Profile {n}"),
            None => name.to_string(),
        },
        // An install for one user adds an id of its own: `Chrome.ABC`.
        None if rest.is_empty() || (rest.starts_with('.') && rest.matches('.').count() == 1) => {
            "Default".to_string()
        }
        None => return None,
    };
    is_safe_folder(&folder).then_some(folder)
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXT: &str = "dklnklfompfninkhpanjobnohejplfnj";

    #[test]
    fn a_window_id_names_its_profile_folder() {
        let folder = |b, id| folder_of_app_id(b, id);
        assert_eq!(folder("chrome", "Chrome").as_deref(), Some("Default"));
        assert_eq!(folder("chrome", "Chrome.ABC").as_deref(), Some("Default"));
        for (browser, id) in [
            ("chrome", "Chrome.UserData.Profile12"),
            ("chrome", "Chrome.ABC.UserData.Profile12"),
            ("msedge", "MSEdge.UserData.Profile12"),
        ] {
            assert_eq!(folder(browser, id).as_deref(), Some("Profile 12"), "{id}");
        }
        assert_eq!(
            folder("msedge", "MSEdge.UserData.Default").as_deref(),
            Some("Default")
        );
        for id in [
            "",
            "MSEdge",
            "ChromeBeta",
            "Chrome._crx_abcdef",
            "Chrome._crx_abcdef.UserData.Profile2",
            "Chrome.Other.Profile2",
            "Chrome.UserData.Profile2x",
            "Chrome.UserData.GuestProfile",
        ] {
            assert_eq!(folder("chrome", id), None, "{id}");
        }
    }

    /// A `User Data` folder with the given (profile folder, stored text) pairs.
    fn user_data(profiles: &[(&str, Option<&str>)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, stored) in profiles {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            if let Some(text) = stored {
                let storage = folder.join("Local Extension Settings").join(EXT);
                std::fs::create_dir_all(&storage).unwrap();
                std::fs::write(storage.join("000003.log"), text.as_bytes()).unwrap();
            }
        }
        dir
    }

    #[test]
    fn the_profile_holding_the_id_is_found() {
        let d = user_data(&[
            ("Default", None),
            ("Profile 1", Some("\u{1}profileId\"aaaa-1111\"")),
            ("Profile 2", Some("\u{1}profileId\"bbbb-2222\"")),
            ("Profile 3", Some("unrelated")),
        ]);
        assert_eq!(
            profile_folder(d.path(), EXT, "bbbb-2222").as_deref(),
            Some("Profile 2")
        );
        assert_eq!(
            profile_folder(d.path(), EXT, "aaaa-1111").as_deref(),
            Some("Profile 1")
        );
    }

    #[test]
    fn no_match_or_two_matches_give_nothing() {
        let d = user_data(&[
            ("Profile 1", Some("\"copy-id\"")),
            ("Profile 2", Some("\"copy-id\"")),
            ("Default", Some("\"only-here\"")),
        ]);
        assert_eq!(profile_folder(d.path(), EXT, "nowhere"), None);
        // A copied profile holds the same id twice: not told apart, not guessed.
        assert_eq!(profile_folder(d.path(), EXT, "copy-id"), None);
        assert_eq!(
            profile_folder(d.path(), EXT, "only-here").as_deref(),
            Some("Default")
        );
        assert_eq!(profile_folder(d.path(), EXT, ""), None);
        assert_eq!(profile_folder(&d.path().join("missing"), EXT, "x"), None);
    }

    #[test]
    fn only_profile_folders_are_looked_at() {
        let d = user_data(&[
            ("Guest Profile", Some("\"guest-id\"")),
            ("System Profile", Some("\"guest-id\"")),
            ("Profile x; calc", Some("\"guest-id\"")),
        ]);
        assert_eq!(profile_folder(d.path(), EXT, "guest-id"), None);
    }

    #[test]
    fn folder_names_for_the_command_line_are_plain() {
        for ok in ["Default", "Profile 1", "Profile 12"] {
            assert!(is_safe_folder(ok), "{ok}");
        }
        for bad in [
            "",
            "Profile 1; calc",
            r"..\x",
            "\"quoted\"",
            " Default",
            "Profile ",
            "Profile 1 --incognito",
            "Work",
            "Guest Profile",
            "Profile 12345",
        ] {
            assert!(!is_safe_folder(bad), "{bad}");
        }
    }

    #[test]
    fn unknown_browsers_have_no_user_data_folder() {
        assert_eq!(user_data_dir("firefox"), None);
    }

    #[test]
    fn snappy_compressed_ldb_and_split_wal_records_are_found() {
        // Test Snappy back-reference decompression (a literal prefix + copy).
        // Uncompressed: "prof-abcd-abcd-1234" (19 bytes):
        // literal "prof-abcd-" (10 bytes: tag = 9<<2 = 36), copy 5 bytes at offset 5
        // ("abcd-": tag = 0b000_001_01 = 5, byte = 5), literal "1234" (4 bytes: tag = 3<<2 = 12).
        let mut snappy = vec![19u8, 9 << 2];
        snappy.extend_from_slice(b"prof-abcd-");
        snappy.extend_from_slice(&[5u8, 5u8]);
        snappy.push(3 << 2);
        snappy.extend_from_slice(b"1234");
        assert_eq!(
            snappy_decompress(&snappy).as_deref(),
            Some(&b"prof-abcd-abcd-1234"[..])
        );

        // Build a minimal valid LevelDB .ldb with one Snappy-compressed data block.
        let mut ldb = Vec::new();
        let data_off = 0u64;
        let data_size = snappy.len() as u64;
        ldb.extend_from_slice(&snappy);
        ldb.push(1); // compression = Snappy
        ldb.extend_from_slice(&0u32.to_le_bytes()); // crc placeholder

        let idx_off = ldb.len() as u64;
        // Index block: 1 entry (shared=0, non_shared=1, val_len=2, key="a", val=BlockHandle(0, data_size))
        let mut idx = vec![0u8, 1, 2, b'a', data_off as u8, data_size as u8];
        idx.extend_from_slice(&0u32.to_le_bytes()); // restart[0]
        idx.extend_from_slice(&1u32.to_le_bytes()); // num_restarts = 1
        let idx_size = idx.len() as u64;
        ldb.extend_from_slice(&idx);
        ldb.push(0); // compression = none
        ldb.extend_from_slice(&0u32.to_le_bytes());

        // 48-byte footer: meta_handle(0,0), index_handle(idx_off, idx_size), zero pad, magic.
        let mut footer = vec![0u8; 48];
        footer[0] = 0;
        footer[1] = 0;
        footer[2] = idx_off as u8;
        footer[3] = idx_size as u8;
        footer[40..48].copy_from_slice(&LEVELDB_TABLE_MAGIC.to_le_bytes());
        ldb.extend_from_slice(&footer);

        // Raw bytes do NOT contain the literal profile id because of Snappy copy.
        assert!(!contains_bytes(&ldb, b"prof-abcd-abcd-1234"));
        assert!(ldb_contains(&ldb, b"prof-abcd-abcd-1234"));

        // WAL record split across a 32 KiB block boundary.
        let mut wal = vec![0u8; LEVELDB_WAL_BLOCK_SIZE + 64];
        // Put a FIRST record at the end of block 0 holding "split-"
        let first_pos = LEVELDB_WAL_BLOCK_SIZE - 7 - 6;
        wal[first_pos + 4..first_pos + 6].copy_from_slice(&6u16.to_le_bytes());
        wal[first_pos + 6] = 2; // First
        wal[first_pos + 7..first_pos + 13].copy_from_slice(b"split-");
        // Fill block 0 before first_pos with a valid Full dummy record so parser reaches first_pos.
        let pad_len = (first_pos - 7) as u16;
        wal[4..6].copy_from_slice(&pad_len.to_le_bytes());
        wal[6] = 1; // Full
                    // Put a LAST record at the start of block 1 holding "id-99"
        let b1 = LEVELDB_WAL_BLOCK_SIZE;
        wal[b1 + 4..b1 + 6].copy_from_slice(&5u16.to_le_bytes());
        wal[b1 + 6] = 4; // Last
        wal[b1 + 7..b1 + 12].copy_from_slice(b"id-99");
        assert!(!contains_bytes(&wal, b"split-id-99"));
        assert!(wal_contains(&wal, b"split-id-99"));
    }

    /// Against this computer's real browsers; prints what it finds. Run with
    /// `cargo test -p cf-browser real_profiles -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the real browser folders"]
    fn real_profiles_are_found_for_the_connected_extensions() {
        let live = crate::default_state_dir().expect("a data folder");
        for (browser, _) in crate::BROWSERS {
            let Some(user_data) = user_data_dir(browser) else {
                println!("{browser}: not installed");
                continue;
            };
            for state in crate::read_live_states(&live, browser) {
                let folder =
                    profile_folder(&user_data, crate::install::EXTENSION_ID, &state.profile_id);
                println!("{browser}: connected extension is in {folder:?}");
            }
        }
    }
}
