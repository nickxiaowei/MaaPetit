// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod webview2;

fn main() {
    #[cfg(target_os = "windows")]
    if let Some(code) = mxu_lib::mouse_guard::maybe_run_cli() {
        std::process::exit(code);
    }

    let _cli = mxu_lib::commands::system::init_cli();

    #[cfg(target_os = "windows")]
    {
        // 设置 WebView2 数据目录为程序所在目录下的 webview_data 文件夹
        // 这样可以避免用户名包含特殊字符（如中文）导致 WebView2 无法创建数据目录的问题
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                let webview_data_dir = exe_dir.join("cache").join("webview_data");
                // 确保目录存在
                let _ = std::fs::create_dir_all(&webview_data_dir);
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_data_dir);
            }
        }

        // Only the Windows-installed Evergreen Runtime is supported.
        std::env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
        std::env::set_var("WEBVIEW2_RELEASE_CHANNELS", "0");
        if !cfg!(debug_assertions) {
            std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
            std::env::remove_var("WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER");
            std::env::remove_var("WEBVIEW2_WAIT_FOR_SCRIPT_DEBUGGER");
        }
        if !webview2::ensure_webview2() {
            std::process::exit(1);
        }

        // 启动时自动请求管理员权限：如果当前不是管理员，则自提权重启并退出当前进程
        // 说明：用户在 UAC 对话框中取消时，ShellExecuteEx 会返回 Err，此时继续以普通权限启动。
        // 调试模式下不请求管理员权限，方便开发调试
        if !cfg!(debug_assertions)
            && !mxu_lib::commands::system::is_elevated()
            && mxu_lib::commands::system::launch_elevated_copy().is_ok()
        {
            std::process::exit(0);
        }
    }

    mxu_lib::run()
}
