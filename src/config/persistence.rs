use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};

use crate::config::model::{builtin_presets, AppConfig};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("DashX");

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("DashX")
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn assets_dir() -> PathBuf {
    config_dir().join("assets")
}

pub fn load_config_from(path: &Path) -> AppConfig {
    let Ok(raw) = fs::read_to_string(path) else {
        return AppConfig::default();
    };
    let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) else {
        return AppConfig::default();
    };
    if cfg.profiles.is_empty() {
        cfg.profiles = builtin_presets();
    }
    if !cfg.profiles.iter().any(|p| p.id == cfg.active_profile_id) {
        cfg.active_profile_id = cfg.profiles[0].id.clone();
    }
    cfg
}

pub fn save_config_atomic(path: &Path, cfg: &AppConfig) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let tmp_path = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
    }
    let src_w: Vec<u16> = tmp_path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
        .map_err(|e| io::Error::other(e.to_string()))?;
    }
    Ok(())
}

pub fn set_autostart_enabled(enabled: bool, exe_path: &Path) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        if enabled {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            );
            if status != ERROR_SUCCESS {
                return Err(format!("RegCreateKeyExW failed: {:?}", status));
            }
            let quoted = format!("\"{}\" --standby", exe_path.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let set_res = RegSetValueExW(hkey, RUN_VALUE, 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
            if set_res != ERROR_SUCCESS {
                return Err(format!("RegSetValueExW failed: {:?}", set_res));
            }
        } else {
            let status = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                0,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if status == ERROR_SUCCESS {
                let _ = RegDeleteValueW(hkey, RUN_VALUE);
                let _ = RegCloseKey(hkey);
            }
        }
        Ok(())
    }
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut data_len: u32 = 0;
        let res = RegQueryValueExW(hkey, RUN_VALUE, None, None, None, Some(&mut data_len));
        let _ = RegCloseKey(hkey);
        res == ERROR_SUCCESS && data_len > 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("dashx_test_{}_{}", nanos, name))
    }

    #[test]
    fn missing_and_corrupt_config_fall_back_to_defaults() {
        let missing = temp_path("missing.json");
        let cfg = load_config_from(&missing);
        assert!(!cfg.profiles.is_empty());
        assert!(cfg.start_in_standby);

        let corrupt = temp_path("corrupt.json");
        fs::write(&corrupt, b"{not valid json!!!").unwrap();
        let cfg2 = load_config_from(&corrupt);
        assert!(!cfg2.profiles.is_empty());
        let _ = fs::remove_file(&corrupt);
    }

    #[test]
    fn empty_profiles_array_is_repaired_on_load() {
        let p = temp_path("empty_profiles.json");
        let mut cfg = AppConfig::default();
        cfg.profiles.clear();
        fs::write(&p, serde_json::to_string(&cfg).unwrap()).unwrap();
        let loaded = load_config_from(&p);
        assert!(!loaded.profiles.is_empty());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn save_config_atomic_roundtrips_cleanly() {
        let dir = temp_path("atomic_dir");
        let file = dir.join("config.json");
        let cfg = AppConfig {
            start_with_windows: true,
            active_profile_id: "dot-only".to_string(),
            ..Default::default()
        };

        save_config_atomic(&file, &cfg).unwrap();
        let loaded = load_config_from(&file);
        assert_eq!(loaded.active_profile_id, "dot-only");
        assert!(loaded.start_with_windows);

        let _ = fs::remove_dir_all(&dir);
    }
}
