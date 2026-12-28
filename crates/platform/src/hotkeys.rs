use std::{
    collections::HashMap,
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSEventType};

// Carbon virtual key codes in A–Z, 0–9 order, matching global-hotkey's macOS backend.
const CHARACTER_KEYS: [u16; 36] = [
    0x00, 0x0b, 0x08, 0x02, 0x0e, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2e, 0x2d, 0x1f, 0x23,
    0x0c, 0x0f, 0x01, 0x11, 0x20, 0x09, 0x0d, 0x07, 0x10, 0x06, 0x1d, 0x12, 0x13, 0x14, 0x15, 0x17,
    0x16, 0x1a, 0x1c, 0x19,
];
const CHARACTERS: &[u8; CHARACTER_KEYS.len()] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
// The macOS backend registers F1–F20.
const FUNCTION_KEYS: [u16; 20] = [
    0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f, 0x69, 0x6b, 0x71, 0x6a,
    0x40, 0x4f, 0x50, 0x5a,
];

/// Record the physical key and modifiers used by macOS global shortcut registration.
pub fn current_shortcut() -> Option<String> {
    let event = NSApplication::sharedApplication(MainThreadMarker::new()?).currentEvent()?;
    if event.r#type() != NSEventType::KeyDown {
        return None;
    }
    recorded_shortcut(event.keyCode(), event.modifierFlags())
}

fn recorded_shortcut(code: u16, flags: NSEventModifierFlags) -> Option<String> {
    use NSEventModifierFlags as Flag;
    if !flags.intersects(Flag::Control | Flag::Option | Flag::Command) {
        return None;
    }
    let mut shortcut = String::new();
    for (flag, label) in [
        (Flag::Control, "Ctrl+"),
        (Flag::Option, "Alt+"),
        (Flag::Shift, "Shift+"),
        (Flag::Command, "Super+"),
    ] {
        if flags.contains(flag) {
            shortcut.push_str(label);
        }
    }
    if let Some(index) = CHARACTER_KEYS.iter().position(|&key| key == code) {
        shortcut.push(char::from(CHARACTERS[index]));
    } else {
        let index = FUNCTION_KEYS.iter().position(|&key| key == code)?;
        shortcut.push('F');
        shortcut.push_str(&(index + 1).to_string());
    }
    Some(shortcut)
}

pub fn display_shortcut(shortcut: &str) -> String {
    display_shortcut_with(shortcut, key_label)
}

fn display_shortcut_with(shortcut: &str, label: impl FnOnce(u16) -> Option<String>) -> String {
    let Ok(key) = shortcut.parse::<HotKey>() else {
        return shortcut.to_owned();
    };
    let mut display = String::new();
    for (flag, name) in [
        (Modifiers::CONTROL, "Control+"),
        (Modifiers::ALT, "Option+"),
        (Modifiers::SHIFT, "Shift+"),
        (Modifiers::SUPER, "Command+"),
    ] {
        if key.mods.contains(flag) {
            display.push_str(name);
        }
    }
    let code = key.key.to_string();
    let token = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        .unwrap_or(&code);
    let translated = CHARACTERS
        .iter()
        .position(|&character| token.as_bytes() == [character])
        .and_then(|index| label(CHARACTER_KEYS[index]));
    display.push_str(translated.as_deref().unwrap_or(token));
    display
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, property: *const c_void) -> *const c_void;
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard_type: u32,
        options: u32,
        dead_key_state: *mut u32,
        capacity: usize,
        length: *mut usize,
        characters: *mut u16,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(value: *const c_void);
}

fn key_label(code: u16) -> Option<String> {
    MainThreadMarker::new()?;
    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    let mut characters = [0; 16];
    let mut length = 0;
    // The layout bytes remain borrowed from the input source until after translation.
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return None;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let layout = if data.is_null() {
            std::ptr::null()
        } else {
            CFDataGetBytePtr(data)
        };
        let status = (!layout.is_null()).then(|| {
            UCKeyTranslate(
                layout,
                code,
                DISPLAY,
                0,
                u32::from(LMGetKbdType()),
                NO_DEAD_KEYS,
                &mut 0,
                characters.len(),
                &mut length,
                characters.as_mut_ptr(),
            )
        });
        CFRelease(source);
        if status != Some(0) {
            return None;
        }
    }
    let label = String::from_utf16(characters.get(..length)?).ok()?;
    (!label.trim().is_empty()).then(|| label.to_uppercase())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Screenshot,
    Clipboard,
    Selection,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Screenshot => "截图翻译",
            Self::Clipboard => "复制后快捷翻译",
            Self::Selection => "划词翻译",
        }
    }

    pub fn default_shortcut(self) -> &'static str {
        match self {
            Self::Screenshot => "Ctrl+Alt+T",
            Self::Clipboard => "Ctrl+Alt+C",
            Self::Selection => "Ctrl+Alt+D",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot-shortcut-v1.json",
            Self::Clipboard => "clipboard-shortcut-v1.json",
            Self::Selection => "selection-shortcut-v1.json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Shortcut {
    pub enabled: bool,
    pub shortcut: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedShortcut {
    version: u8,
    #[serde(flatten)]
    value: Shortcut,
}

type Bindings = HashMap<Action, HotKey>;

struct Handler {
    bindings: Mutex<Bindings>,
    on_pressed: Box<dyn Fn(Action) + Send + Sync>,
}

// global-hotkey accepts only one process-wide callback. Keep its owner scoped to the manager.
static HANDLER: Mutex<Weak<Handler>> = Mutex::new(Weak::new());

pub struct Hotkeys {
    dir: PathBuf,
    handler: Arc<Handler>,
    manager: GlobalHotKeyManager,
    pub warnings: Vec<String>,
}

impl Hotkeys {
    /// Register on the macOS main thread. Dropping the manager unregisters its shortcuts.
    pub fn register(
        dir: &Path,
        on_pressed: impl Fn(Action) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        if HANDLER.lock().unwrap().upgrade().is_some() {
            return Err("快捷键服务已启动".into());
        }
        let manager = GlobalHotKeyManager::new().map_err(|e| format!("启动快捷键服务失败：{e}"))?;
        GlobalHotKeyEvent::set_event_handler(Some(|event| {
            let handler = HANDLER.lock().unwrap().upgrade();
            if let Some(handler) = handler {
                let action = pressed(&handler.bindings.lock().unwrap(), event);
                if let Some(action) = action {
                    (handler.on_pressed)(action);
                }
            }
        }));
        let (bindings, warnings) = register_bindings(dir, |key| {
            manager
                .register(key)
                .map_err(|e| format!("注册快捷键失败：{e}"))
        });
        let handler = Arc::new(Handler {
            bindings: Mutex::new(bindings),
            on_pressed: Box::new(on_pressed),
        });
        *HANDLER.lock().unwrap() = Arc::downgrade(&handler);
        Ok(Self {
            dir: dir.to_owned(),
            manager,
            handler,
            warnings,
        })
    }
    pub fn settings(&self, action: Action) -> Result<Shortcut, String> {
        read_settings(&self.dir, action)
    }

    pub fn set(&mut self, action: Action, value: Shortcut) -> Result<(), String> {
        let mut bindings = self.handler.bindings.lock().unwrap().clone();
        let result = set_binding(&self.dir, &mut bindings, action, value, |key, add| {
            if add {
                self.manager
                    .register(key)
                    .map_err(|e| format!("注册快捷键失败：{e}"))
            } else {
                self.manager
                    .unregister(key)
                    .map_err(|e| format!("注销快捷键失败：{e}"))
            }
        });
        *self.handler.bindings.lock().unwrap() = bindings;
        result?;
        self.warnings
            .retain(|warning| !warning.starts_with(action.name()));
        Ok(())
    }
}

fn pressed(bindings: &Bindings, event: GlobalHotKeyEvent) -> Option<Action> {
    if event.state != HotKeyState::Pressed {
        return None;
    }
    bindings
        .iter()
        .find_map(|(&action, key)| (key.id() == event.id).then_some(action))
}

fn read_settings(dir: &Path, action: Action) -> Result<Shortcut, String> {
    match std::fs::read(dir.join(action.file())) {
        Ok(data) => {
            let saved: SavedShortcut = serde_json::from_slice(&data)
                .map_err(|error| format!("解析快捷键设置失败：{error}"))?;
            if saved.version != 1 {
                return Err("快捷键设置版本不受支持".into());
            }
            Ok(saved.value)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Shortcut {
            enabled: true,
            shortcut: action.default_shortcut().into(),
        }),
        Err(error) => Err(format!("读取快捷键设置失败：{error}")),
    }
}

fn parse_key(value: &str) -> Result<HotKey, String> {
    let key = value
        .parse::<HotKey>()
        .map_err(|error| format!("快捷键格式无效：{error}"))?;
    if matches!(key.key, Code::F21 | Code::F22 | Code::F23 | Code::F24) {
        return Err("macOS 全局快捷键仅支持 F1–F20".into());
    }
    if !key
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
    {
        return Err("快捷键必须包含 Control、Option 或 Command 修饰键".into());
    }
    Ok(key)
}

fn check_available(bindings: &Bindings, key: HotKey) -> Result<(), String> {
    if bindings.values().any(|&bound| bound == key) {
        return Err("该快捷键已用于另一个翻译操作，请选择其他组合".into());
    }
    Ok(())
}

fn register_bindings(
    dir: &Path,
    mut register: impl FnMut(HotKey) -> Result<(), String>,
) -> (Bindings, Vec<String>) {
    let mut bindings = HashMap::new();
    let mut warnings = Vec::new();
    for action in [Action::Screenshot, Action::Clipboard, Action::Selection] {
        let result = read_settings(dir, action).and_then(|settings| {
            if settings.enabled {
                let key = parse_key(&settings.shortcut)?;
                check_available(&bindings, key)?;
                register(key)?;
                bindings.insert(action, key);
            }
            Ok(())
        });
        if let Err(error) = result {
            warnings.push(format!("{}：{error}", action.name()));
        }
    }
    (bindings, warnings)
}

fn set_binding(
    dir: &Path,
    bindings: &mut Bindings,
    action: Action,
    mut value: Shortcut,
    mut register: impl FnMut(HotKey, bool) -> Result<(), String>,
) -> Result<(), String> {
    value.shortcut = value.shortcut.trim().to_owned();
    let next = value
        .enabled
        .then(|| parse_key(&value.shortcut))
        .transpose()?;
    let old = bindings.get(&action).copied();
    if let Some(key) = next
        && next != old
    {
        check_available(bindings, key)?;
    }
    // Stage the file before changing the live bindings. Publish it by atomic rename.
    let save_error = |e| format!("保存快捷键设置失败：{e}");
    std::fs::create_dir_all(dir).map_err(save_error)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(save_error)?;
    serde_json::to_writer(&mut file, &SavedShortcut { version: 1, value })
        .map_err(|e| save_error(e.into()))?;
    file.as_file().sync_all().map_err(save_error)?;
    if next != old
        && let Some(key) = next
    {
        register(key, true)?;
    }
    let commit: Result<(), String> = (|| {
        if next != old
            && let Some(key) = old
        {
            register(key, false)?;
            bindings.remove(&action);
        }
        file.persist(dir.join(action.file()))
            .map_err(|e| save_error(e.error))?;
        Ok(())
    })();
    if let Err(mut error) = commit {
        if let Some(key) = old
            && !bindings.contains_key(&action)
        {
            match register(key, true) {
                Ok(()) => {
                    bindings.insert(action, key);
                }
                Err(e) => error.push_str(&format!("；恢复原快捷键失败：{e}")),
            }
        }
        if next != old
            && let Some(key) = next
            && let Err(e) = register(key, false)
        {
            error.push_str(&format!("；撤销新快捷键失败：{e}"));
        }
        return Err(error);
    }
    if let Some(key) = next {
        bindings.insert(action, key);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_and_display_use_the_same_physical_positions() {
        let qwertz = |code| match code {
            0x06 => Some("Y".into()),
            0x10 => Some("Z".into()),
            _ => None,
        };
        for (code, recorded, displayed) in
            [(0x06, "Alt+Z", "Option+Y"), (0x10, "Alt+Y", "Option+Z")]
        {
            let shortcut = recorded_shortcut(code, NSEventModifierFlags::Option).unwrap();
            assert_eq!(shortcut, recorded);
            assert_eq!(display_shortcut_with(&shortcut, qwertz), displayed);
        }
        assert_eq!(display_shortcut_with("Cmd+KeyY", qwertz), "Command+Z");
        assert_eq!(display_shortcut_with("Cmd+Digit7", qwertz), "Command+7");
        assert_eq!(display_shortcut_with("Super+F24", qwertz), "Command+F24");
    }

    #[test]
    fn recording_preserves_shift_and_requires_a_primary_modifier() {
        use NSEventModifierFlags as Flag;
        for (code, digit) in [(0x13, 2), (0x16, 6), (0x17, 5), (0x1d, 0)] {
            assert_eq!(
                recorded_shortcut(
                    code,
                    Flag::Control | Flag::Option | Flag::Shift | Flag::Command
                ),
                Some(format!("Ctrl+Alt+Shift+Super+{digit}"))
            );
            assert_eq!(recorded_shortcut(code, Flag::Shift), None);
        }
        assert_eq!(recorded_shortcut(0x18, Flag::Command), None);
    }

    #[test]
    fn accepts_only_function_keys_the_macos_backend_can_register() {
        let flags = NSEventModifierFlags::Option;
        assert_eq!(recorded_shortcut(0x5a, flags).as_deref(), Some("Alt+F20"));
        assert!(parse_key("Alt+F20").is_ok());
        for number in 21..=24 {
            assert!(parse_key(&format!("Alt+F{number}")).is_err());
        }
    }

    #[test]
    fn can_disable_a_saved_unsupported_function_key() {
        let dir = tempfile::tempdir().unwrap();
        let action = Action::Selection;
        let path = dir.path().join(action.file());
        std::fs::write(
            &path,
            r#"{"version":1,"enabled":true,"shortcut":"Alt+F24"}"#,
        )
        .unwrap();
        let (mut bindings, warnings) = register_bindings(dir.path(), |_| Ok(()));
        assert_eq!(warnings.len(), 1);
        let disabled = shortcut(false, "Alt+F24");
        set_binding(
            dir.path(),
            &mut bindings,
            action,
            disabled.clone(),
            |_, _| panic!("unsupported key never reached the backend"),
        )
        .unwrap();
        assert_eq!(read_settings(dir.path(), action).unwrap(), disabled);
    }

    fn event(shortcut: &str, state: HotKeyState) -> GlobalHotKeyEvent {
        GlobalHotKeyEvent {
            id: shortcut.parse::<HotKey>().unwrap().id(),
            state,
        }
    }

    #[test]
    fn missing_settings_use_the_legacy_defaults_and_dispatch_on_press_only() {
        let dir = tempfile::tempdir().unwrap();
        let (bindings, warnings) = register_bindings(dir.path(), |_| Ok(()));
        assert!(warnings.is_empty());
        assert_eq!(bindings.len(), 3);
        for (shortcut, action) in [
            ("Ctrl+Alt+T", Action::Screenshot),
            ("Ctrl+Alt+C", Action::Clipboard),
            ("Ctrl+Alt+D", Action::Selection),
        ] {
            assert_eq!(
                pressed(&bindings, event(shortcut, HotKeyState::Pressed)),
                Some(action)
            );
            assert_eq!(
                pressed(&bindings, event(shortcut, HotKeyState::Released)),
                None
            );
        }
        assert_eq!(
            pressed(&bindings, event("Ctrl+Alt+X", HotKeyState::Pressed)),
            None
        );
    }

    #[test]
    fn honors_saved_shortcuts_and_disabled_actions() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("clipboard-shortcut-v1.json"),
            r#"{"version":1,"enabled":false,"shortcut":"Ctrl+Alt+C"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("selection-shortcut-v1.json"),
            r#"{"version":1,"enabled":true,"shortcut":"Cmd+Shift+Y"}"#,
        )
        .unwrap();
        let (bindings, warnings) = register_bindings(dir.path(), |_| Ok(()));
        assert!(warnings.is_empty());
        assert_eq!(bindings.len(), 2);
        assert_eq!(
            pressed(&bindings, event("Cmd+Shift+Y", HotKeyState::Pressed)),
            Some(Action::Selection)
        );
    }

    #[test]
    fn duplicate_combination_keeps_the_first_action() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("selection-shortcut-v1.json"),
            r#"{"version":1,"enabled":true,"shortcut":"Control+Option+C"}"#,
        )
        .unwrap();
        let (bindings, warnings) = register_bindings(dir.path(), |_| Ok(()));
        assert_eq!(
            pressed(&bindings, event("Ctrl+Alt+C", HotKeyState::Pressed)),
            Some(Action::Clipboard)
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("划词翻译"));
    }

    #[test]
    fn system_conflict_does_not_disable_the_other_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        let clipboard = event("Ctrl+Alt+C", HotKeyState::Pressed);
        let (bindings, warnings) = register_bindings(dir.path(), |key| {
            if key.id() == clipboard.id {
                return Err("已被占用".into());
            }
            Ok(())
        });
        assert_eq!(pressed(&bindings, clipboard), None);
        assert_eq!(
            pressed(&bindings, event("Ctrl+Alt+D", HotKeyState::Pressed)),
            Some(Action::Selection)
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("复制后快捷翻译"));
    }

    #[test]
    fn invalid_saved_settings_never_register_a_fallback() {
        let dir = tempfile::tempdir().unwrap();
        for data in [
            "{",
            r#"{"version":2,"enabled":true,"shortcut":"Option+D"}"#,
            r#"{"version":1,"enabled":true,"shortcut":"Shift+D"}"#,
        ] {
            std::fs::write(dir.path().join("selection-shortcut-v1.json"), data).unwrap();
            let (bindings, warnings) = register_bindings(dir.path(), |_| Ok(()));
            assert_eq!(bindings.len(), 2);
            assert_eq!(
                pressed(&bindings, event("Ctrl+Alt+C", HotKeyState::Pressed)),
                Some(Action::Clipboard)
            );
            assert_eq!(warnings.len(), 1);
        }
    }

    fn shortcut(enabled: bool, value: &str) -> Shortcut {
        Shortcut {
            enabled,
            shortcut: value.into(),
        }
    }

    #[test]
    fn screenshot_conflicts_with_selection_without_overwriting_it() {
        let dir = tempfile::tempdir().unwrap();
        let (mut bindings, _) = register_bindings(dir.path(), |_| Ok(()));
        let action = Action::Screenshot;
        assert!(
            set_binding(
                dir.path(),
                &mut bindings,
                action,
                shortcut(true, "Ctrl+Alt+D"),
                |_, _| panic!()
            )
            .is_err()
        );
        set_binding(
            dir.path(),
            &mut bindings,
            action,
            shortcut(false, "Ctrl+Alt+T"),
            |_, add| {
                assert!(!add);
                Ok(())
            },
        )
        .unwrap();
        assert!(dir.path().join("screenshot-shortcut-v1.json").exists());
        assert!(
            !register_bindings(dir.path(), |_| Ok(()))
                .0
                .contains_key(&action)
        );
    }

    #[test]
    fn changes_and_disables_live_shortcuts_and_persists_legacy_format() {
        let dir = tempfile::tempdir().unwrap();
        let (mut bindings, _) = register_bindings(dir.path(), |_| Ok(()));
        let action = Action::Selection;
        let mut events = vec![];
        for enabled in [true, false] {
            let value = shortcut(enabled, "Cmd+Shift+Y");
            set_binding(
                dir.path(),
                &mut bindings,
                action,
                value.clone(),
                |key, add| {
                    events.push((key, add));
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(read_settings(dir.path(), action).unwrap(), value);
            assert_eq!(
                pressed(&bindings, event("Ctrl+Alt+D", HotKeyState::Pressed)),
                None
            );
            assert_eq!(
                pressed(&bindings, event("Cmd+Shift+Y", HotKeyState::Pressed)),
                enabled.then_some(action)
            );
            let bytes = std::fs::read(dir.path().join("selection-shortcut-v1.json")).unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                serde_json::json!({"version":1,"enabled":enabled,"shortcut":"Cmd+Shift+Y"})
            );
            assert_eq!(register_bindings(dir.path(), |_| Ok(())).0, bindings);
        }
        let old = "Ctrl+Alt+D".parse().unwrap();
        let new = "Cmd+Shift+Y".parse().unwrap();
        assert_eq!(events, [(new, true), (old, false), (new, false)]);
    }

    #[test]
    fn local_and_native_conflicts_leave_the_previous_binding_intact() {
        let dir = tempfile::tempdir().unwrap();
        let (mut bindings, _) = register_bindings(dir.path(), |_| Ok(()));
        let original = bindings.clone();
        let action = Action::Selection;
        for value in ["Shift+A", "Control+Option+C"] {
            assert!(
                set_binding(
                    dir.path(),
                    &mut bindings,
                    action,
                    shortcut(true, value),
                    |_, _| panic!()
                )
                .is_err()
            );
        }
        assert!(
            set_binding(
                dir.path(),
                &mut bindings,
                action,
                shortcut(true, "Cmd+J"),
                |_, add| {
                    assert!(add);
                    Err("occupied".into())
                }
            )
            .is_err()
        );
        assert_eq!(bindings, original);
        assert_eq!(
            read_settings(dir.path(), action).unwrap(),
            shortcut(true, "Ctrl+Alt+D")
        );
    }

    #[test]
    fn failed_persistence_rolls_back_the_active_binding() {
        let dir = tempfile::tempdir().unwrap();
        let (mut bindings, _) = register_bindings(dir.path(), |_| Ok(()));
        let original = bindings.clone();
        let mut registered =
            std::collections::HashSet::from(["Ctrl+Alt+D".parse::<HotKey>().unwrap()]);
        std::fs::create_dir(dir.path().join("selection-shortcut-v1.json")).unwrap();
        assert!(
            set_binding(
                dir.path(),
                &mut bindings,
                Action::Selection,
                shortcut(true, "Cmd+J"),
                |key, add| {
                    if add {
                        assert!(registered.insert(key));
                    } else {
                        assert!(registered.remove(&key));
                    }
                    Ok(())
                }
            )
            .is_err()
        );
        assert_eq!(
            registered,
            std::collections::HashSet::from(["Ctrl+Alt+D".parse().unwrap()])
        );
        assert_eq!(bindings, original);
    }
}
