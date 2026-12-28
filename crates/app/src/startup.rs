use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

use fanyi_core::{Config, has_config, import_legacy_config, load_config};
use fanyi_platform::{LegacySettings, read_legacy_settings};

pub struct DataDirectoryLock {
    file: File,
}

impl gpui::Global for DataDirectoryLock {}

impl DataDirectoryLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        let error = |e| format!("无法锁定数据目录 {}：{e}", dir.display());
        fs::create_dir_all(dir).map_err(error)?;
        // Keep the lock file in place. The OS releases its lock when the process exits.
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".instance.lock"))
            .map_err(error)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(TryLockError::WouldBlock) => {
                Err("此数据目录已由另一个应用实例使用。请先退出该实例。".into())
            }
            Err(TryLockError::Error(e)) => Err(error(e)),
        }
    }
}

impl Drop for DataDirectoryLock {
    fn drop(&mut self) {
        // Release immediately even if a subprocess is between fork and exec.
        let _ = self.file.unlock();
    }
}

pub fn startup(
    home: &Path,
    isolated: Option<&Path>,
) -> Result<(PathBuf, Config, DataDirectoryLock), String> {
    let dir = isolated
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join("Library/Application Support/com.fanyifanyi.app"));
    let lock = DataDirectoryLock::acquire(&dir)?;
    if isolated.is_none() && !has_config(&dir)? {
        let webkit = home.join("Library/WebKit/com.fanyifanyi.app/WebsiteData");
        match read_legacy_settings(&webkit)? {
            Some(LegacySettings::Metadata(raw)) => import_legacy_config(&dir, Some(&raw), None)?,
            Some(LegacySettings::Inline(raw)) => import_legacy_config(&dir, None, Some(&raw))?,
            None => false,
        };
    }
    let config = load_config(&dir)?;
    Ok((dir, config, lock))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanyi_core::{HistoryProvider, HistoryStore, api_key, save_config};
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    // Seed the old on-disk format independently of the new serializers.
    const LEGACY_FILES: &[(&str, &str)] = &[
        (
            "history-v1.json",
            r#"{"version":1,"enabled":false,"entries":[
                {"id":"recent","completedAt":3000000000,"kind":"desk","sourceText":"red","translatedText":"红色","engine":{"provider":"microsoft"},"favorite":false},
                {"id":"saved","completedAt":1,"kind":"screenshot","sourceText":"apple","translatedText":"苹果","engine":{"provider":"ai","modelId":"old","modelName":"旧模型"},"favorite":true}
            ]}"#,
        ),
        (
            "screenshot-shortcut-v1.json",
            r#"{"version":1,"enabled":true,"shortcut":"Cmd+Shift+Y"}"#,
        ),
        (
            "selection-shortcut-v1.json",
            r#"{"version":1,"enabled":false,"shortcut":"Ctrl+Alt+D"}"#,
        ),
        (
            "clipboard-shortcut-v1.json",
            r#"{"version":1,"enabled":true,"shortcut":"Ctrl+Alt+V"}"#,
        ),
    ];

    fn check_upgraded_files(dir: &Path) {
        let history = HistoryStore::new(dir.join("history-v1.json"))
            .get(3_000_000_000)
            .unwrap();
        assert!(!history.enabled);
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].translated_text, "红色");
        assert!(history.entries[1].favorite);
        assert_eq!(history.entries[1].engine.model_id.as_deref(), Some("old"));
        for &(name, contents) in LEGACY_FILES {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), contents);
        }
        for name in ["ai-config-v1.json", "secrets.json"] {
            assert_eq!(
                fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(
            !fs::read_to_string(dir.join("ai-config-v1.json"))
                .unwrap()
                .contains("fixture-")
        );
    }

    fn fixture(label: &str) -> (PathBuf, PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "fanyi-upgrade-{label}-{}-{}",
            std::process::id(),
            fanyi_core::now_millis().unwrap()
        ));
        let origin = home.join("Library/WebKit/com.fanyifanyi.app/WebsiteData/Default/a/a");
        fs::create_dir_all(origin.join("LocalStorage")).unwrap();
        let part = b"\x05\0\0\0\x01tauri\x09\0\0\0\x01localhost\0";
        fs::write(origin.join("origin"), part.repeat(2)).unwrap();
        let db = origin.join("LocalStorage/localstorage.sqlite3");
        let dir = home.join("Library/Application Support/com.fanyifanyi.app");
        fs::create_dir_all(&dir).unwrap();
        for &(name, contents) in LEGACY_FILES {
            fs::write(dir.join(name), contents).unwrap();
        }
        (home, db)
    }

    #[test]
    fn metadata_wins_over_inline_and_preserves_existing_model_keys_after_restart() {
        let (home, db) = fixture("both");
        let dir = home.join("Library/Application Support/com.fanyifanyi.app");
        let secrets = br#"{"ai-config:model:one:apiKey":"fixture-one","ai-config:model:two:apiKey":"fixture-two"}"#;
        let path = dir.join("secrets.json");
        fs::write(&path, secrets).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let metadata = r#"{"version":1,"activeModelId":"two","translationProvider":"microsoft","models":[{"id":"one","name":"一","baseURL":"https://example.test","model":"one","hasApiKey":true},{"id":"two","name":"翻译 🌏","baseURL":"https://example.test","model":"two","hasApiKey":true}]}"#;
        let stale = r#"{"activeModelId":"one","models":[{"id":"one","name":"旧版","baseURL":"https://old.test","model":"old","apiKey":"stale"}]}"#;
        assert!(Command::new("/usr/bin/sqlite3")
            .args(["-batch", "-init", "/dev/null"]).arg(&db)
            .arg(format!("PRAGMA encoding='UTF-16le'; CREATE TABLE ItemTable(key TEXT, value BLOB); INSERT INTO ItemTable VALUES ('ai_configs', CAST('{stale}' AS BLOB)), ('ai_config_metadata_v1', CAST('{metadata}' AS BLOB));"))
            .status().unwrap().success());
        let database = fs::read(&db).unwrap();
        let (_, mut config, lock) = startup(&home, None).unwrap();
        assert_eq!(config.active_model_id, "two");
        assert_eq!(config.active_model().unwrap().name, "翻译 🌏");
        assert_eq!(config.translation_provider, HistoryProvider::Microsoft);
        config.set_active_model(&dir, "one").unwrap();
        config.set_provider(&dir, HistoryProvider::Ai).unwrap();
        drop(lock);
        assert_eq!(startup(&home, None).unwrap().1, config);
        assert_eq!(api_key(&dir, "one").unwrap(), "fixture-one");
        assert_eq!(api_key(&dir, "two").unwrap(), "fixture-two");
        assert_eq!(fs::read(path).unwrap(), secrets);
        assert_eq!(fs::read(db).unwrap(), database);
        check_upgraded_files(&dir);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn isolated_startup_skips_webkit_and_direct_upgrade_runs_only_once() {
        let (home, db) = fixture("inline");
        fs::write(&db, b"broken").unwrap();
        let isolated = home.join("test");
        assert_eq!(
            startup(&home, Some(&isolated)).unwrap().1,
            Config::default()
        );
        assert!(startup(&home, None).is_err());
        let dir = home.join("Library/Application Support/com.fanyifanyi.app");
        assert!(!has_config(&dir).unwrap());
        assert_eq!(fs::read(&db).unwrap(), b"broken");
        for &(name, contents) in LEGACY_FILES {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), contents);
        }

        fs::remove_file(&db).unwrap();
        // Use SQLite's UTF-16LE database encoding to produce a WebKit-style BLOB.
        let data = r#"{"activeModelId":"model-2","translationProvider":"ai","models":[{"id":"model-2","name":"翻译","baseURL":"https://example.test","model":"demo","apiKey":"fixture-key"}]}"#;
        assert!(Command::new("/usr/bin/sqlite3")
            .args(["-batch", "-init", "/dev/null"]).arg(&db)
            .arg(format!("PRAGMA encoding='UTF-16le'; CREATE TABLE ItemTable(key TEXT, value BLOB); INSERT INTO ItemTable VALUES ('ai_configs', CAST('{data}' AS BLOB));"))
            .status().unwrap().success());

        let database = fs::read(&db).unwrap();
        fs::create_dir(dir.join("secrets.json")).unwrap();
        assert!(startup(&home, None).is_err());
        assert!(!has_config(&dir).unwrap());
        assert_eq!(fs::read(&db).unwrap(), database);
        fs::remove_dir(dir.join("secrets.json")).unwrap();

        let (actual_dir, mut config, lock) = startup(&home, None).unwrap();
        assert_eq!(actual_dir, dir);
        assert_eq!(config.active_model_id, "model-2");
        assert_eq!(config.active_model().unwrap().name, "翻译");
        assert_eq!(config.translation_provider, HistoryProvider::Ai);
        assert_eq!(api_key(&dir, "model-2").unwrap(), "fixture-key");
        config.translation_provider = HistoryProvider::Microsoft;
        save_config(&dir, &config).unwrap();
        assert_eq!(fs::read(&db).unwrap(), database);
        fs::write(db, b"broken again").unwrap();
        drop(lock);
        assert_eq!(startup(&home, None).unwrap().1, config);
        check_upgraded_files(&dir);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_second_start_is_blocked_before_recovering_settings_in_the_same_directory() {
        let (home, _) = fixture("instance-lock");
        let isolated = home.join("isolated");
        let (dir, _, lock) = startup(&home, None).unwrap();
        let pending = dir.join(".ai-config-v1.pending");
        fs::write(&pending, serde_json::to_vec(&Config::default()).unwrap()).unwrap();

        assert!(matches!(startup(&home, None), Err(error) if error.contains("另一个应用实例")));
        assert!(pending.is_file());
        assert!(startup(&home, Some(&isolated)).is_ok());

        drop(lock);
        assert_eq!(startup(&home, None).unwrap().1, Config::default());
        assert!(!pending.exists());
        fs::remove_dir_all(home).unwrap();
    }
}
