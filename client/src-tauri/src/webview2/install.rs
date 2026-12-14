//! Use a preinstalled runtime or the local fixed runtime selected in main.rs.
use super::detection::{is_webview2_disabled, is_webview2_installed};
use super::dialog::CustomDialog;
use std::path::PathBuf;


pub fn get_webview2_runtime_dir() -> Result<PathBuf, String> {
    let project_dir = mxu_lib::commands::utils::get_exe_directory()?;
    Ok(project_dir.join("cache").join("webview2_runtime"))
}

pub fn ensure_webview2() -> bool {
    if is_webview2_disabled().is_none() && is_webview2_installed() {
        return true;
    }
    CustomDialog::show_error("WebView2 不可用", "请先离线安装或启用 Microsoft Edge WebView2 运行时。");
    false
}
