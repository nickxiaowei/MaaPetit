//! WebView2 Evergreen 安装状态与组策略检测

use winsafe::co::{KEY, REG_OPTION, RRF};
use winsafe::{RegistryValue, HKEY};

/// WebView2 Evergreen registers a version under EdgeUpdate for either the
/// current user or the machine.
pub fn is_webview2_installed() -> bool {
    let registry_locations: &[(HKEY, &str)] = &[
        (
            HKEY::LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY::LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY::CURRENT_USER,
            r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
    ];

    registry_locations.iter().any(|(root, path)| {
        let Ok(hkey) = root.RegOpenKeyEx(Some(path), REG_OPTION::NoValue, KEY::READ) else {
            return false;
        };
        matches!(
            hkey.RegGetValue(None, Some("pv"), RRF::RT_REG_SZ),
            Ok(RegistryValue::Sz(version)) if !version.is_empty() && version != "0.0.0.0"
        )
    })
}

/// Detect WebView2 policy overrides that prevent use of Windows Evergreen.
pub fn is_webview2_disabled() -> Option<String> {
    let policy_path = r"Software\Policies\Microsoft\Edge\WebView2\BrowserExecutableFolder";
    let executable = std::env::current_exe().ok();
    let executable_name = executable
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str());
    let app_ids = [
        "*",
        "org.maapetit.desktop",
        "mxu.exe",
        executable_name.unwrap_or("MaaPetit.exe"),
    ];
    for root in [HKEY::LOCAL_MACHINE, HKEY::CURRENT_USER] {
        if let Ok(key) = root.RegOpenKeyEx(Some(policy_path), REG_OPTION::NoValue, KEY::READ) {
            if app_ids.iter().any(|app_id| {
                key.RegGetValue(None, Some(app_id), RRF::RT_REG_SZ).is_ok()
            }) {
                return Some("组策略指定了自定义 WebView2 运行时目录。".to_string());
            }
        }
    }

    // 检查 Windows 功能中 WebView2 是否被禁用
    // 通过检查 Windows 可选功能状态
    let feature_paths = [(
        HKEY::LOCAL_MACHINE,
        r"SOFTWARE\Policies\Microsoft\EdgeWebView",
    )];

    for (root, path) in &feature_paths {
        let result = root.RegOpenKeyEx(Some(path), REG_OPTION::NoValue, KEY::READ);

        if let Ok(hkey) = result {
            // 检查 Enabled 值
            let value_result = hkey.RegGetValue(None, Some("Enabled"), RRF::RT_REG_DWORD);

            if let Ok(RegistryValue::Dword(dword_value)) = value_result {
                if dword_value == 0 {
                    return Some("WebView2 已被组策略禁用".to_string());
                }
            }
        }
    }

    // 检查 IFEO (Image File Execution Options) 禁用
    // Edge Blocker v2.0 等工具使用这种方式禁用 Edge/WebView2
    // 通过设置 Debugger 值来阻止进程启动
    // 注意：我们只检查 WebView2 进程，不检查 Edge 浏览器进程
    let ifeo_targets = [("msedgewebview2.exe", "WebView2 进程 (msedgewebview2.exe)")];

    for (exe_name, display_name) in &ifeo_targets {
        let ifeo_path = format!(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\{}",
            exe_name
        );
        let result =
            HKEY::LOCAL_MACHINE.RegOpenKeyEx(Some(&ifeo_path), REG_OPTION::NoValue, KEY::READ);

        if let Ok(hkey) = result {
            // 检查是否存在 Debugger 值（用于阻止进程启动）
            let value_result = hkey.RegGetValue(None, Some("Debugger"), RRF::RT_REG_SZ);

            if let Ok(RegistryValue::Sz(debugger_value)) = value_result {
                // 存在 Debugger 值，表示进程被 IFEO 拦截
                if !debugger_value.is_empty() {
                    // 如果 Debugger 值不为空，说明被拦截了
                    return Some(format!(
                        "{} 已被 IFEO 禁用\r\n(可能使用了 Edge Blocker 等工具)",
                        display_name
                    ));
                }
            }
        }
    }

    None
}
