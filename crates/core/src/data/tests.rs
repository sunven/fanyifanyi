use super::*;
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fanyi-config-{}-{}-{}",
            std::process::id(),
            now_millis().unwrap(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn changing_provider_keeps_the_original_key_and_model_id() {
    let f = Fixture::new();
    let dir = &f.0;
    let mut config = load_config(dir).unwrap();
    assert_eq!(config.translation_provider, HistoryProvider::Google);
    let id = &config.active_model_id;
    set_api_key(dir, id, "test-token").unwrap();
    config.translation_provider = HistoryProvider::Ai;
    save_config(dir, &config).unwrap();
    assert_eq!(load_config(dir).unwrap(), config);
    assert_eq!(api_key(dir, id).unwrap(), "test-token");
    set_api_key(dir, id, "").unwrap();
    assert_eq!(api_key(dir, id).unwrap(), "");
}

const OLD_METADATA: &str = r#"{"version":1,"activeModelId":"test-model","translationProvider":"ai","models":[{"id":"test-model","name":"测试","baseURL":"https://example.test/v1","model":"example","hasApiKey":true}]}"#;
const OLD_INLINE: &str = r#"{"activeModelId":"test-model","models":[{"id":"test-model","name":"旧模型","baseURL":"https://example.test/v1","model":"example","apiKey":"inline"}]}"#;

#[test]
fn imports_metadata_and_preserves_existing_keys_and_later_settings() {
    let f = Fixture::new();
    set_api_key(&f.0, "test-model", "saved-key").unwrap();
    assert!(import_legacy_config(&f.0, Some(OLD_METADATA), Some(OLD_INLINE)).unwrap());
    assert_eq!(api_key(&f.0, "test-model").unwrap(), "saved-key");
    let mut imported = load_config(&f.0).unwrap();
    assert_eq!(imported.active_model_id, "test-model");
    assert_eq!(imported.translation_provider, HistoryProvider::Ai);
    imported.translation_provider = HistoryProvider::Microsoft;
    save_config(&f.0, &imported).unwrap();
    assert!(!import_legacy_config(&f.0, Some(OLD_METADATA), None).unwrap());
    assert_eq!(load_config(&f.0).unwrap(), imported);
}

#[test]
fn malformed_import_can_be_retried_and_preserves_unrelated_keys() {
    let f = Fixture::new();
    set_api_key(&f.0, "other-model", "keep").unwrap();
    assert!(import_legacy_config(&f.0, Some("{"), None).is_err());
    assert!(!has_config(&f.0).unwrap());
    assert!(import_legacy_config(&f.0, None, Some(OLD_INLINE)).unwrap());
    assert_eq!(load_config(&f.0).unwrap().active_model_id, "test-model");
    assert_eq!(api_key(&f.0, "test-model").unwrap(), "inline");
    assert_eq!(api_key(&f.0, "other-model").unwrap(), "keep");
}

#[test]
fn retries_after_keys_were_saved_before_config() {
    let f = Fixture::new();
    set_api_key(&f.0, "test-model", "inline").unwrap();
    let secrets = fs::read(f.0.join("secrets.json")).unwrap();
    assert!(!has_config(&f.0).unwrap());

    assert!(import_legacy_config(&f.0, None, Some(OLD_INLINE)).unwrap());
    assert_eq!(fs::read(f.0.join("secrets.json")).unwrap(), secrets);
    assert_eq!(
        load_config(&f.0).unwrap().translation_provider,
        HistoryProvider::Google
    );
}

#[test]
fn rejects_invalid_models_before_importing_any_keys() {
    let f = Fixture::new();
    let invalid = OLD_INLINE.replace("旧模型", "");
    assert!(import_legacy_config(&f.0, None, Some(&invalid)).is_err());
    assert!(!has_config(&f.0).unwrap());
    assert!(!f.0.join("secrets.json").exists());
}

#[test]
fn changing_provider_and_active_model_works_without_access_to_keys() {
    let f = Fixture::new();
    let mut config = Config::default();
    config.models.push(Model {
        id: "second".into(),
        ..config.models[0].clone()
    });
    save_config(&f.0, &config).unwrap();
    fs::write(f.0.join("secrets.json"), b"unreadable").unwrap();
    config.set_provider(&f.0, HistoryProvider::Ai).unwrap();
    config.set_active_model(&f.0, "second").unwrap();
    assert_eq!(config.active_model_id, "second");
    assert_eq!(config.translation_provider, HistoryProvider::Ai);
    assert!(config.set_active_model(&f.0, "missing").is_err());
    assert_eq!(load_config(&f.0).unwrap(), config);
    assert_eq!(fs::read(f.0.join("secrets.json")).unwrap(), b"unreadable");
}

fn draft() -> Model {
    Model {
        id: String::new(),
        name: "Test".into(),
        base_url: "https://example.test/v1".into(),
        model: "example".into(),
    }
}

#[test]
fn saving_a_draft_changes_only_its_own_key_and_keeps_keys_out_of_metadata() {
    let f = Fixture::new();
    let mut config = Config::default();
    set_api_key(&f.0, "default-1", "keep").unwrap();
    let id = config.save_model(&f.0, draft(), "draft-token").unwrap();
    assert_ne!(id, "");
    assert_eq!(config.active_model_id, "default-1");
    assert_eq!(config.models.len(), 2);
    assert_eq!(api_key(&f.0, &id).unwrap(), "draft-token");
    let metadata = fs::read_to_string(f.0.join("ai-config-v1.json")).unwrap();
    assert!(!metadata.contains("draft-token"));
    let mut edit = config.models[1].clone();
    edit.name = "Renamed".into();
    assert_eq!(
        config.save_model(&f.0, edit.clone(), "new-key").unwrap(),
        id
    );
    assert_eq!(api_key(&f.0, &id).unwrap(), "new-key");
    config.save_model(&f.0, edit.clone(), "").unwrap();
    assert_eq!(api_key(&f.0, &id).unwrap(), "");
    assert_eq!(api_key(&f.0, "default-1").unwrap(), "keep");
    assert_eq!(config.models[1], edit);
    edit.base_url = " ".into();
    assert!(config.save_model(&f.0, edit, "invalid").is_err());
    assert_eq!(api_key(&f.0, &id).unwrap(), "");
    assert_eq!(load_config(&f.0).unwrap(), config);
}

#[test]
fn deleting_the_active_model_selects_the_first_remaining_model_and_keeps_the_last_one() {
    let f = Fixture::new();
    let mut config = Config::default();
    set_api_key(&f.0, "default-1", "remove").unwrap();
    let id = config.save_model(&f.0, draft(), "keep").unwrap();
    config.delete_model(&f.0, "default-1").unwrap();
    assert_eq!(config.active_model_id, id);
    assert!(config.delete_model(&f.0, &id).is_err());
    assert_eq!(load_config(&f.0).unwrap(), config);
    assert_eq!(api_key(&f.0, "default-1").unwrap(), "");
    assert_eq!(api_key(&f.0, &id).unwrap(), "keep");
}

#[test]
fn resetting_models_clears_only_catalog_keys_and_blocks_legacy_reimport() {
    let f = Fixture::new();
    let mut config = Config::default();
    set_api_key(&f.0, "other", "keep").unwrap();
    set_api_key(&f.0, "default-1", "old").unwrap();
    let id = config.save_model(&f.0, draft(), "saved").unwrap();
    config.set_provider(&f.0, HistoryProvider::Ai).unwrap();
    config.reset(&f.0).unwrap();
    assert_eq!(config, Config::default());
    assert!(!import_legacy_config(&f.0, Some(OLD_METADATA), None).unwrap());
    assert_eq!(load_config(&f.0).unwrap(), config);
    assert_eq!(api_key(&f.0, "other").unwrap(), "keep");
    assert_eq!(api_key(&f.0, "default-1").unwrap(), "");
    assert_eq!(api_key(&f.0, &id).unwrap(), "");
}

#[test]
fn a_failed_model_edit_preserves_the_previous_endpoint_and_key() {
    let f = Fixture::new();
    let mut config = Config::default();
    let original = config.clone();
    set_api_key(&f.0, "default-1", "original").unwrap();
    let mut edit = config.models[0].clone();
    edit.base_url = "https://new.test".into();
    fs::create_dir(f.0.join("ai-config-v1.json")).unwrap();
    assert!(config.save_model(&f.0, edit, "changed").is_err());
    assert_eq!(config, original);
    assert_eq!(api_key(&f.0, "default-1").unwrap(), "original");
}

#[test]
fn startup_finishes_both_sides_of_an_interrupted_model_edit() {
    for key_already_saved in [false, true] {
        let f = Fixture::new();
        let mut config = Config::default();
        config.models[0].base_url = "https://new.test".into();
        set_api_key(&f.0, "default-1", "changed").unwrap();
        if !key_already_saved {
            fs::rename(f.0.join("secrets.json"), f.0.join(".secrets.pending")).unwrap();
            set_api_key(&f.0, "default-1", "original").unwrap();
        }
        write_json(&f.0.join(".ai-config-v1.pending"), &config).unwrap();
        assert!(has_config(&f.0).unwrap());
        assert_eq!(load_config(&f.0).unwrap(), config);
        assert_eq!(api_key(&f.0, "default-1").unwrap(), "changed");
    }
}

#[test]
fn a_request_for_an_old_endpoint_cannot_use_a_replacement_key() {
    let f = Fixture::new();
    let mut config = Config::default();
    let original = config.models[0].clone();
    let mut edit = original.clone();
    edit.base_url = "https://new.test".into();
    config.save_model(&f.0, edit.clone(), "new-key").unwrap();
    assert!(model_api_key(&f.0, &original).is_err());
    assert_eq!(model_api_key(&f.0, &edit).unwrap(), "new-key");
}

#[test]
fn a_stale_provider_change_cannot_restore_an_old_model_endpoint() {
    let f = Fixture::new();
    let mut config = Config::default();
    let mut stale = config.clone();
    let mut edit = config.models[0].clone();
    edit.base_url = "https://new.test".into();
    config.save_model(&f.0, edit, "new-key").unwrap();
    assert!(stale.set_provider(&f.0, HistoryProvider::Ai).is_err());
    assert_eq!(load_config(&f.0).unwrap(), config);
}
