use serde::{Deserialize, Serialize};
use std::path::Path;

const KEY_PATH: &str = r"Software\Classes\pixiv";
const COMMAND_PATH: &str = r"Software\Classes\pixiv\shell\open\command";
const CALLBACK_ARG: &str = "-pixiv-callback";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Backup {
    #[serde(default)]
    existed: bool,
    #[serde(default)]
    command: String,
}

pub fn enable(exe_path: &str, backup_path: &Path) -> Result<(), String> {
    let exe_path = exe_path.trim();
    if exe_path.is_empty() {
        return Err("无法获取程序路径".into());
    }
    if !Path::new(exe_path).exists() {
        return Err("找不到程序文件: 系统找不到指定的文件。".into());
    }
    let (existed, old_cmd) = read_current();
    let already_ours = old_cmd.contains(CALLBACK_ARG);
    if !already_ours {
        write_backup(backup_path, &Backup { existed, command: old_cmd })
            .map_err(|e| format!("备份原 pixiv:// 关联失败: {e}"))?;
    }
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu
            .create_subkey(KEY_PATH)
            .map_err(|e| format!("创建协议键失败: {e}"))?;
        k.set_value("", &"LiAphotos Pixiv 登录".to_string())
            .map_err(|e| format!("写入协议名称失败: {e}"))?;
        k.set_value("URL Protocol", &"".to_string())
            .map_err(|e| format!("写入 URL Protocol 标记失败: {e}"))?;
        let cmd = format!("\"{exe_path}\" {CALLBACK_ARG} \"%1\"");
        let (ck, _) = hkcu
            .create_subkey(COMMAND_PATH)
            .map_err(|e| format!("创建协议命令键失败: {e}"))?;
        ck.set_value("", &cmd)
            .map_err(|e| format!("写入协议命令失败: {e}"))?;
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_path, backup_path);
        return Err("自动捕获目前只支持 Windows".into());
    }
    Ok(())
}

pub fn disable(backup_path: &Path) -> Result<(), String> {
    let (b, has_backup) = read_backup(backup_path)?;
    let (_, current) = read_current();
    let ours = current.contains(CALLBACK_ARG);
    if has_backup && b.existed {
        set_command(&b.command).map_err(|e| format!("恢复原 pixiv:// 关联失败: {e}"))?;
    } else if ours {
        delete_key_tree();
    }
    if has_backup {
        match std::fs::remove_file(backup_path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("删除协议备份失败: {e}")),
        }
    }
    Ok(())
}

pub fn is_enabled(exe_path: &str) -> bool {
    let (_, cmd) = read_current();
    if !cmd.contains(CALLBACK_ARG) {
        return false;
    }
    let exe_path = exe_path.trim();
    if exe_path.is_empty() {
        return true;
    }
    cmd.to_lowercase().contains(&exe_path.to_lowercase())
}

fn read_current() -> (bool, String) {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE};
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if hkcu.open_subkey_with_flags(KEY_PATH, KEY_QUERY_VALUE).is_err() {
            return (false, String::new());
        }
        if let Ok(ck) = hkcu.open_subkey_with_flags(COMMAND_PATH, KEY_QUERY_VALUE) {
            let cmd: String = ck.get_value("").unwrap_or_default();
            return (true, cmd);
        }
        (true, String::new())
    }
    #[cfg(not(windows))]
    {
        (false, String::new())
    }
}

fn set_command(command: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (ck, _) = hkcu.create_subkey(COMMAND_PATH).map_err(|e| e.to_string())?;
        ck.set_value("", &command.to_string()).map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = command;
        Ok(())
    }
}

fn delete_key_tree() {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for p in [
            r"Software\Classes\pixiv\shell\open\command",
            r"Software\Classes\pixiv\shell\open",
            r"Software\Classes\pixiv\shell",
            r"Software\Classes\pixiv",
        ] {
            let _ = hkcu.delete_subkey_all(p);
        }
    }
}

fn write_backup(path: &Path, b: &Backup) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let data = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    std::fs::write(path, data).map_err(|e| e.to_string())
}

fn read_backup(path: &Path) -> Result<(Backup, bool), String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let b: Backup = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            Ok((b, true))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Backup::default(), false)),
        Err(e) => Err(e.to_string()),
    }
}
