use std::{fs, path::Path, process::Command};

pub enum LegacySettings {
    Metadata(String),
    Inline(String),
}

// WebKit serializes the top-level and client origins as length-prefixed
// scheme and host strings and an absent port. Both must be tauri://localhost.
const TAURI: &[u8] = b"\x05\0\0\0\x01tauri\x09\0\0\0\x01localhost\0";

pub fn read_legacy_settings(website_data: &Path) -> Result<Option<LegacySettings>, String> {
    let root = website_data.join("Default");
    let error = |e: std::io::Error| format!("读取旧版存储目录失败：{e}");
    if !root.try_exists().map_err(error)? {
        return Ok(None);
    }
    for site in fs::read_dir(root).map_err(error)? {
        let site = site.map_err(error)?;
        if !site.file_type().map_err(error)?.is_dir() {
            continue;
        }
        for client in fs::read_dir(site.path()).map_err(error)? {
            let client = client.map_err(error)?;
            if !client.file_type().map_err(error)?.is_dir() {
                continue;
            }
            let origin = client.path().join("origin");
            if !origin.try_exists().map_err(error)?
                || fs::read(origin).map_err(error)?.strip_prefix(TAURI) != Some(TAURI)
            {
                continue;
            }
            let db = client.path().join("LocalStorage/localstorage.sqlite3");
            if db.try_exists().map_err(error)?
                && let Some(settings) = read_database(&db)?
            {
                return Ok(Some(settings));
            }
        }
    }
    Ok(None)
}

fn read_database(db: &Path) -> Result<Option<LegacySettings>, String> {
    // Keep binary values, including embedded newlines, out of the shell and logs.
    let result = Command::new("/usr/bin/sqlite3")
        .args([
            "-readonly",
            "-batch",
            "-init",
            "/dev/null",
            "-list",
            "-noheader",
        ])
        .arg(db)
        .arg(
            "SELECT key, hex(value) FROM ItemTable
              WHERE key IN ('ai_config_metadata_v1', 'ai_configs')
              ORDER BY key = 'ai_config_metadata_v1' DESC LIMIT 1",
        )
        .output()
        .map_err(|e| format!("打开旧版数据库失败：{e}"))?;
    if !result.status.success() {
        return Err("无法读取旧版数据库，请退出旧版后重试".into());
    }
    if result.stdout.is_empty() {
        return Ok(None);
    }
    let invalid = "旧版配置编码无效";
    let row = std::str::from_utf8(&result.stdout).map_err(|_| invalid)?;
    let (key, hex) = row.trim_end().split_once('|').ok_or(invalid)?;
    if !hex.is_ascii() || !hex.len().is_multiple_of(4) {
        return Err(invalid.into());
    }
    let units = (0..hex.len())
        .step_by(4)
        .map(|i| u16::from_str_radix(&hex[i..i + 4], 16).map(u16::swap_bytes))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid)?;
    let value = String::from_utf16(&units).map_err(|_| invalid)?;
    Ok(Some(if key == "ai_config_metadata_v1" {
        LegacySettings::Metadata(value)
    } else {
        LegacySettings::Inline(value)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(dir: &Path, origin: &[u8], key: &str, contents: &str) -> std::path::PathBuf {
        fs::create_dir_all(dir.join("LocalStorage")).unwrap();
        fs::write(dir.join("origin"), origin).unwrap();
        let db = dir.join("LocalStorage/localstorage.sqlite3");
        let hex: String = contents
            .encode_utf16()
            .map(|v| format!("{:04X}", v.swap_bytes()))
            .collect();
        assert!(Command::new("/usr/bin/sqlite3")
            .args(["-batch", "-init", "/dev/null"])
            .arg(&db)
            .arg(format!("CREATE TABLE ItemTable(key TEXT, value BLOB); INSERT INTO ItemTable VALUES ('{key}', x'{hex}');"))
            .status().unwrap().success());
        db
    }

    const RELEASE: &[u8] =
        b"\x05\0\0\0\x01tauri\x09\0\0\0\x01localhost\0\x05\0\0\0\x01tauri\x09\0\0\0\x01localhost\0";

    #[test]
    fn reads_only_the_release_origin_without_changing_its_database() {
        let root = tempfile::tempdir().unwrap();
        let value = r#"{"name":"测试 🦀"}"#;
        let client = root.path().join("Default/hash/hash");
        let db = fixture(&client, b"http://localhost", "ai_config_metadata_v1", value);
        assert!(read_legacy_settings(root.path()).unwrap().is_none());
        fs::write(client.join("origin"), RELEASE).unwrap();
        let before = fs::read(&db).unwrap();
        assert!(
            matches!(read_legacy_settings(root.path()).unwrap(), Some(LegacySettings::Metadata(raw)) if raw == value)
        );
        assert_eq!(fs::read(db).unwrap(), before);
    }

    #[test]
    fn skips_a_matching_database_that_has_no_model_settings() {
        let root = tempfile::tempdir().unwrap();
        let site = root.path().join("Default/site");
        fs::create_dir_all(site.join("one")).unwrap();
        fs::create_dir_all(site.join("two")).unwrap();
        let mut clients = fs::read_dir(&site).unwrap();
        let first = clients.next().unwrap().unwrap().path();
        let second = clients.next().unwrap().unwrap().path();
        fixture(&first, RELEASE, "unrelated", "");
        let value = r#"{"name":"model"}"#;
        fixture(&second, RELEASE, "ai_configs", value);

        assert!(
            matches!(read_legacy_settings(root.path()).unwrap(), Some(LegacySettings::Inline(raw)) if raw == value)
        );
    }
}
