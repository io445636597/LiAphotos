pub const MIN_COL_W: f32 = 230.0;
pub const GAP: f32 = 10.0;
pub const BUFFER: f32 = 150.0;

pub fn col_count_for(content_w: f32) -> usize {
    ((content_w / MIN_COL_W).floor() as i64).max(2) as usize
}

pub fn col_width_for(content_w: f32, col_count: usize) -> f32 {
    if col_count == 0 {
        0.0
    } else {
        (content_w - GAP * (col_count as f32 - 1.0)) / col_count as f32
    }
}

#[derive(Debug, Clone)]
pub struct MasonryItem {
    pub id: i64,
    pub w: f64,
    pub h: f64,
    pub page: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct Cell {
    pub index: usize,
    pub id: i64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub page: i32,
}

#[derive(Debug, Clone, Default)]
pub struct MasonryLayout {
    pub cells: Vec<Cell>,
    pub height: f32,
    pub order: Vec<i64>,
}

pub fn compute_masonry(items: &[MasonryItem], content_w: f32) -> MasonryLayout {
    let col_count = col_count_for(content_w);
    let col_w = col_width_for(content_w, col_count);
    if items.is_empty() || col_w <= 0.0 {
        return MasonryLayout::default();
    }
    let mut col_bottom = vec![0.0f32; col_count];
    let mut cells = Vec::with_capacity(items.len());
    for (index, it) in items.iter().enumerate() {
        let ratio = if it.w > 0.0 && it.h > 0.0 { (it.h / it.w) as f32 } else { 1.0 };
        let h = (col_w * ratio).round();
        let mut min = 0usize;
        for i in 1..col_count {
            if col_bottom[i] < col_bottom[min] {
                min = i;
            }
        }
        let x = (min as f32 * (col_w + GAP)).round();
        let y = col_bottom[min];
        cells.push(Cell { index, id: it.id, x, y, w: col_w, h, page: it.page });
        col_bottom[min] = y + h + GAP;
    }
    let height = (col_bottom.iter().cloned().fold(0.0f32, f32::max) - GAP).max(0.0);
    let mut order_cells = cells.clone();
    order_cells.sort_by(|a, b| {
        a.y.partial_cmp(&b.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    let order = order_cells.iter().map(|c| c.id).collect();
    MasonryLayout { cells, height, order }
}

pub fn visible_cells<'a>(layout: &'a MasonryLayout, scroll_top: f32, viewport_h: f32) -> Vec<&'a Cell> {
    let top = scroll_top - BUFFER;
    let bottom = scroll_top + viewport_h + BUFFER;
    layout
        .cells
        .iter()
        .filter(|c| c.y + c.h >= top && c.y <= bottom)
        .collect()
}

pub fn page_at_scroll(cells: &[Cell], scroll_top: f32, viewport_h: f32) -> Option<i32> {
    let probe = scroll_top + viewport_h * 0.5;
    let mut best: Option<&Cell> = None;
    for c in cells {
        if c.y <= probe && c.y + c.h >= probe {
            return Some(c.page);
        }
        if c.y > probe {
            if best.map_or(true, |b| c.y < b.y) {
                best = Some(c);
            }
        }
    }
    best.map(|c| c.page)
}

pub fn page_start_y(cells: &[Cell], page: i32) -> Option<f32> {
    let mut best: Option<f32> = None;
    for c in cells {
        if c.page != page {
            continue;
        }
        best = Some(match best {
            Some(b) => b.min(c.y),
            None => c.y,
        });
    }
    if best.is_some() {
        return best;
    }
    for c in cells {
        if c.page <= page {
            continue;
        }
        best = Some(match best {
            Some(b) => b.min(c.y),
            None => c.y,
        });
    }
    best
}

pub fn format_size(kb: i64) -> String {
    if kb <= 0 {
        return "—".into();
    }
    if kb >= 1024 {
        format!("{:.1} MB", kb as f64 / 1024.0)
    } else {
        format!("{kb} KB")
    }
}

pub fn format_date(s: &str) -> String {
    if s.is_empty() {
        return "—".into();
    }
    let t = s.replace('T', " ");
    if t.len() >= 16 {
        t[..16].to_string()
    } else {
        t
    }
}

pub fn num_wan(n: Option<i64>) -> String {
    match n {
        None => "—".into(),
        Some(n) if n >= 10000 => format!("{:.1} 万", n as f64 / 10000.0),
        Some(n) => n.to_string(),
    }
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

pub fn exe_path() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub fn local_hhmm() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut st) };
        format!("{:02}:{:02}", st.wHour, st.wMinute)
    }
    #[cfg(not(windows))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
    }
}

/// 切换最大化/还原。gpui 的 `zoom_window` 只会执行最大化，这里自己做成切换。
pub fn toggle_window_zoom(window: &gpui_kit::Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsZoomed, ShowWindowAsync, SW_MAXIMIZE, SW_RESTORE,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        let hwnd = win.hwnd.get() as *mut core::ffi::c_void;
        unsafe {
            let cmd = if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE };
            // 必须用异步版本：同步 ShowWindow 会在点击事件派发途中同步发送 WM_SIZE，
            // GPUI 来不及重建渲染目标，界面会停在旧尺寸。gpui 自己的 maximize 也是异步的。
            let _ = ShowWindowAsync(hwnd, cmd);
        }
    }
    #[cfg(not(windows))]
    {
        window.zoom_window();
    }
}

/// 把已释放但仍留在进程堆空闲链表里的大块内存还给系统（Windows 堆默认不主动归还）。
/// 只在滚动/预览停止、没有在途加载时调用，避免频繁重排。
pub fn trim_process_heap() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapCompact};
        HeapCompact(GetProcessHeap(), 0);
    }
}

/// 无边框窗口的窗口外观：Windows 11 上强制启用 DWM 圆角。
pub fn apply_window_chrome(window: &gpui_kit::Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        let hwnd = win.hwnd.get() as *mut core::ffi::c_void;
        unsafe {
            // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
            let pref: u32 = 2;
            windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                hwnd,
                33,
                &pref as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window;
    }
}
