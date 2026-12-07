//! WebView2 系统运行时检测（仅 Windows）。

mod detection;

use winsafe::{co::MB, prelude::Handle, HWND};

pub fn ensure_webview2() -> bool {
    let reason = match detection::is_webview2_disabled() {
        Some(reason) => reason,
        None if detection::is_webview2_installed() => return true,
        None => "未找到系统安装的 WebView2 Evergreen 运行时。".to_string(),
    };

    let _ = HWND::NULL.MessageBox(
        &format!("{reason}\r\n\r\n请检查 Windows 的 WebView2 设置，或从 https://aka.ms/webview2installer 安装微软 Evergreen Runtime，然后重启 MaaPetit。"),
        "WebView2 不可用",
        MB::OK | MB::ICONERROR,
    );
    false
}
