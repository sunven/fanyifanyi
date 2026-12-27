use serde_json::Value;
use std::{ffi::CString, fs, io, os::unix::fs::PermissionsExt, path::Path, process::Command};

pub fn bundle(executable: &Path) -> Result<&Path, String> {
    executable
        .ancestors()
        .nth(3)
        .filter(|app| {
            app.extension().is_some_and(|ext| ext == "app")
                && executable.ends_with("Contents/MacOS/fanyifanyi")
        })
        .ok_or_else(|| "请从已安装的应用程序执行更新".into())
}

pub fn replace(app: &Path, version: &str, archive: &[u8]) -> io::Result<()> {
    let parent = app
        .parent()
        .ok_or_else(|| io::Error::other("找不到应用目录"))?;
    let stage = tempfile::Builder::new()
        .prefix(".fanyi-update-")
        .tempdir_in(parent)?;
    unpack_and_swap(app, stage.path(), version, archive)
}

fn unpack_and_swap(app: &Path, stage: &Path, version: &str, archive: &[u8]) -> io::Result<()> {
    fs::write(stage.join("update.tar.gz"), archive)?;
    if !Command::new("/usr/bin/tar")
        .args(["-xzf", "update.tar.gz"])
        .current_dir(stage)
        .output()?
        .status
        .success()
    {
        return Err(io::Error::other("无法解压更新包"));
    }

    let new = stage.join("fanyifanyi.app");
    let plist = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(new.join("Contents/Info.plist"))
        .output()?;
    let data: Value = serde_json::from_slice(&plist.stdout)?;
    let executable = new.join("Contents/MacOS/fanyifanyi").symlink_metadata()?;
    if new.is_symlink()
        || data["CFBundleIdentifier"] != "com.fanyifanyi.app"
        || data["CFBundleExecutable"] != "fanyifanyi"
        || data["CFBundleShortVersionString"] != version
        || !executable.is_file()
        || executable.permissions().mode() & 0o111 == 0
    {
        return Err(io::Error::other("更新包与应用或版本不匹配"));
    }
    if !Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "--architecture", "arm64"])
        .arg(&new)
        .output()?
        .status
        .success()
    {
        return Err(io::Error::other("更新应用的代码签名或架构无效"));
    }

    // macOS exchanges both directories atomically. An error leaves the installed app in place.
    const RENAME_SWAP: u32 = 2;
    unsafe extern "C" {
        fn renamex_np(
            old: *const std::ffi::c_char,
            new: *const std::ffi::c_char,
            flags: u32,
        ) -> i32;
    }
    let app = CString::new(app.as_os_str().as_encoded_bytes())?;
    let new = CString::new(new.as_os_str().as_encoded_bytes())?;
    // SAFETY: Both C strings are NUL-terminated and live through the call.
    if unsafe { renamex_np(app.as_ptr(), new.as_ptr(), RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_installs_from_a_running_app_bundle() {
        assert!(bundle(Path::new("/tmp/debug/fanyifanyi")).is_err());
        assert!(bundle(Path::new("/tmp/bad/Contents/MacOS/fanyifanyi")).is_err());
        let exe = Path::new("/tmp/新版.app/Contents/MacOS/fanyifanyi");
        assert_eq!(bundle(exe).unwrap(), Path::new("/tmp/新版.app"));
    }

    #[test]
    fn failed_install_keeps_current_app_then_valid_bundle_can_replace_it() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let current = root.join("翻译 翻译.app");
        fs::create_dir(&current).unwrap();
        let old = current.join("original");
        fs::write(&old, "old").unwrap();
        let contents = root.join("fanyifanyi.app/Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        let executable = contents.join("MacOS/fanyifanyi");
        fs::write(&executable, "new").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            contents.join("Info.plist"),
            r#"<plist version="1.0"><dict>
          <key>CFBundleIdentifier</key><string>com.fanyifanyi.app</string>
          <key>CFBundleExecutable</key><string>fanyifanyi</string>
          <key>CFBundleShortVersionString</key><string>0.9.0</string>
        </dict></plist>"#,
        )
        .unwrap();
        let pack = || {
            let archive = Command::new("/usr/bin/tar")
                .args(["-czf", "-", "fanyifanyi.app"])
                .current_dir(root)
                .output()
                .unwrap();
            assert!(archive.status.success());
            archive.stdout
        };
        assert!(replace(&current, "0.9.0", b"invalid archive").is_err());
        assert!(replace(&current, "0.9.0", &pack()).is_err());
        fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-", "fanyifanyi.app"])
                .current_dir(root)
                .output()
                .unwrap()
                .status
                .success()
        );
        let archive = pack();
        assert!(replace(&current, "0.10.0", &archive).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"old");
        replace(&current, "0.9.0", &archive).unwrap();
        assert!(!old.exists());
        assert!(
            fs::read(current.join("Contents/MacOS/fanyifanyi")).unwrap()
                == fs::read(executable).unwrap()
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    }
}
