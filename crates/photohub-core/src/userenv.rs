/// Persist a per-user environment variable (HKCU\Environment) and broadcast WM_SETTINGCHANGE.
pub fn set(name: &str, value: &str) -> Result<(), String> {
    std::env::set_var(name, value);
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey("Environment")
            .map_err(|e| format!("打开用户环境变量注册表失败: {e}"))?;
        key.set_value(name, &value.to_string())
            .map_err(|e| format!("写入用户环境变量失败: {e}"))?;
        broadcast_environment_change();
    }
    Ok(())
}

#[cfg(windows)]
fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let env: Vec<u16> = "Environment\0".encode_utf16().collect();
    let mut result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
}
