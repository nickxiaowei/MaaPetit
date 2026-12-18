//! Web 服务器
//!
//! 基于 axum 提供 HTTP API，供浏览器客户端（本机/已授权的局域网）访问。
//! 与 Tauri invoke IPC 并列，实现同一套后端状态的双通道访问。

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
#[cfg(not(debug_assertions))]
use rust_embed::RustEmbed;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};

use maapetit_config::AppConfigState;
use maapetit_maa::{
    diagnose_win32_windows, emit_callback_event, emit_config_changed, emit_state_changed,
    find_adb_devices, find_gamescope_instances, find_win32_windows, find_wlroots_sockets,
    get_cached_image, post_screencap, AgentConfig, ControllerConfig, EventBus, MaaState,
    ReleaseControllerOutcome, TaskConfig, TaskStart,
};

mod account;
mod assets;
mod credentials;
mod diagnostics;
mod frontend;
mod logs;
mod project;
mod server;
mod session;
mod socket;
pub use server::{ServerHandle, WebServer, WebSettings};
pub use session::SessionSnapshot;
/// Web 服务器默认监听端口
pub const DEFAULT_PORT: u16 = 12701;
/// 端口搜索范围上限
const MAX_PORT_ATTEMPTS: u16 = 10;

/// 创建并绑定不可被子进程继承的异步 TcpListener。
///
/// `tokio::net::TcpListener::bind` 在 Windows 下经由 `mio` 调用 `WinSock::socket()`，
/// 默认未设置 `WSA_FLAG_NO_HANDLE_INHERIT`，导致监听套接字及其 `accept` 的连接句柄
/// 会在 `Command::spawn()`（如 Agent 子进程或 `tauri::process::restart()` 拉起的新进程）
/// 时被子进程继承；只要任一子进程尚未退出，原端口就会永久滞留在 `LISTENING` 状态，
/// 造成客户端每次重启都被迫回退到 `port + 1` 且无法退回。
///
/// 改用 `std::net::TcpListener::bind`（Windows 底层原子使用 `WSA_FLAG_NO_HANDLE_INHERIT`，
/// Unix 使用 `SOCK_CLOEXEC`），并在 Windows 下额外清除 `HANDLE_FLAG_INHERIT` 后转为非阻塞
/// `tokio::net::TcpListener`。
fn bind_non_inheritable_listener(addr: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let std_listener = std::net::TcpListener::bind(addr)?;
    #[cfg(windows)]
    disable_socket_inheritance(&std_listener)?;
    std_listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(std_listener)
}

#[cfg(windows)]
fn disable_socket_inheritance(listener: &std::net::TcpListener) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Foundation::{
        SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT,
    };

    let raw = listener.as_raw_socket() as *mut std::ffi::c_void;
    unsafe {
        SetHandleInformation(HANDLE(raw), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))
            .map_err(|e| std::io::Error::from_raw_os_error(e.code().0))?;
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebServerInfo {
    running: bool,
    port: Option<u16>,
    allow_lan_access: bool,
    lan_addresses: Vec<LanAddress>,
}

#[derive(Clone, serde::Serialize)]
struct LanAddress {
    ip: Ipv4Addr,
    name: String,
}

pub fn web_server_info(handle: Option<&ServerHandle>) -> WebServerInfo {
    let listener = handle.and_then(ServerHandle::listener);
    WebServerInfo {
        running: listener.is_some(),
        port: listener.map(|(port, _)| port),
        allow_lan_access: listener.is_some_and(|(_, lan)| lan),
        lan_addresses: handle.map(|h| h.lan_addresses.clone()).unwrap_or_default(),
    }
}

fn private_host(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private())
}

/// axum 应用共享状态
#[derive(Clone)]
struct WebState {
    sessions: Arc<session::Sessions>,
    app_config: Arc<AppConfigState>,
    maa_state: Arc<MaaState>,
    events: Arc<EventBus>,
    actual_port: u16,
    allow_lan_access: bool,
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

/// LAN requests require an exact private Host/Origin match and explicit consent.
fn is_allowed_origin(
    origin: &str,
    request_host: Option<&str>,
    actual_port: u16,
    allow_lan_access: bool,
) -> bool {
    // Tauri WebView 内嵌源（macOS/Linux: tauri://localhost；Windows WebView2: http(s)://tauri.localhost）
    if origin.eq_ignore_ascii_case("tauri://localhost")
        || origin.eq_ignore_ascii_case("http://tauri.localhost")
        || origin.eq_ignore_ascii_case("https://tauri.localhost")
    {
        return true;
    }

    let Ok(uri) = origin.parse::<axum::http::Uri>() else {
        return false;
    };
    let Some(scheme) = uri.scheme_str() else {
        return false;
    };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    let Some(authority) = uri.authority() else {
        return false;
    };
    let origin_host = authority.host();
    if origin_host.is_empty() {
        return false;
    }
    if uri.query().is_some() || !matches!(uri.path(), "" | "/") {
        return false;
    }

    let origin_port = uri
        .port_u16()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    let is_dev_vite_port = cfg!(debug_assertions) && scheme == "http" && origin_port == 1420;
    let port_matches = (actual_port > 0 && origin_port == actual_port) || is_dev_vite_port;

    if is_loopback_host(origin_host) {
        return port_matches;
    }

    allow_lan_access && port_matches && private_host(origin_host)
        && request_host.is_some_and(|host| authority.as_str() == host)
}

fn is_allowed_origin_value(
    origin: &HeaderValue,
    headers: &HeaderMap,
    actual_port: u16,
    allow_lan_access: bool,
) -> bool {
    let Ok(origin_str) = origin.to_str() else {
        return false;
    };
    let request_host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    is_allowed_origin(origin_str, request_host, actual_port, allow_lan_access)
}

fn is_api_request_origin_allowed(
    method: &Method,
    headers: &HeaderMap,
    actual_port: u16,
    allow_lan_access: bool,
) -> bool {
    if let Some(origin) = headers.get(header::ORIGIN) {
        return is_allowed_origin_value(origin, headers, actual_port, allow_lan_access);
    }

    // 拦截不带 Origin 的跨站状态变更请求（例如浏览器 simple POST / 表单 CSRF）
    let is_state_changing = matches!(
        *method,
        Method::POST | Method::PUT | Method::DELETE | Method::PATCH
    );
    if is_state_changing {
        if let Some(fetch_site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            if fetch_site.eq_ignore_ascii_case("cross-site") {
                return false;
            }
        }
    }

    true
}

async fn enforce_api_origin(
    State(state): State<WebState>,
    req: Request,
    next: Next,
) -> axum::response::Response {
    let headers = req.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<axum::http::uri::Authority>().ok());
    let valid_host = host.as_ref().is_some_and(|h| {
        (is_loopback_host(h.host()) || (state.allow_lan_access && private_host(h.host())))
            && h.port_u16().unwrap_or(80) == state.actual_port
    });
    if !valid_host
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v == "cross-site" || v == "same-site")
        || !is_api_request_origin_allowed(
            req.method(),
            req.headers(),
            state.actual_port,
            state.allow_lan_access,
        )
    {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "拒绝来自未授权来源的跨域请求" })),
        )
            .into_response();
    }
    next.run(req).await
}

/// Each route table generates its router and the anonymous-request test cases together.
macro_rules! protected_routes {
    ($visibility:vis fn $name:ident; $($method:ident $path:literal => $handler:path),+ $(,)?) => {
        $visibility fn $name()->Router<WebState>{
            Router::new()$(.route($path,axum::routing::$method($handler)))+
        }
        #[cfg(test)]
        $visibility const ENDPOINTS:&[(&str,&str)]=&[$((stringify!($method),$path)),+];
    };
}
mod maa;
protected_routes! {
    fn business_routes;
    post "/preflight" => project::preflight,
    get "/runs" => project::history,
    get "/interface" => project::get_interface,
    get "/account-state" => account::get_account_state,
    get "/album-sync" => account::read_album_sync,
    get "/redeem-codes" => account::get_redeem_codes_state,
    post "/redeem-codes/status" => account::set_redeem_code_status,
    get "/fishing-stats" => account::get_fishing_stats,
    post "/fishing-stats/clear" => account::clear_fishing_stats,
    post "/fishing/flick-calibration/reset" => account::reset_flick_calibration,
    get "/harvest-stats" => account::get_harvest_stats,
    post "/harvest-stats/clear" => account::clear_harvest_stats,
    post "/stats-accounts/delete" => account::delete_stats_account,
    get "/diagnostics/integrity" => diagnostics::integrity,
    post "/diagnostics/integrity/recheck" => diagnostics::recheck_integrity,
    post "/storage/usage" => diagnostics::usage,
    post "/storage/cleanup" => diagnostics::cleanup,
    post "/storage/logs" => diagnostics::logs,
    get "/credentials" => credentials::status,
    post "/credentials/set" => credentials::set,
    post "/credentials/remove" => credentials::remove,
    get "/config/backups" => project::backups,
    post "/config/backups" => project::backup,
    post "/config/export" => project::export,
    get "/config" => project::get_config,
    put "/config" => project::put_config,
    post "/config" => project::put_config,
    post "/background-image" => assets::upload,
    get "/background-image" => assets::get_background_image,
    get "/ws" => socket::ws_upgrade,
    get "/system/locked" => diagnostics::locked,
    post "/maa/save-draw" => diagnostics::draw,
    get "/logs" => logs::get_all_logs,
    get "/feedback-nodes" => logs::feedback_nodes,
    post "/logs/:id" => logs::push_log,
    delete "/logs/:id" => logs::clear_instance_logs,
    get "/heartbeat" => session::browser_heartbeat,
    get "/system/is-elevated" => handle_is_elevated,
    get "/assets/project" => assets::project_asset,
    get "/sessions" => session::list,
    post "/sessions/revoke" => session::revoke,
    delete "/session" => session::logout,
}

/// Normalize before CORS so all origin checks see the same authority.
async fn normalize_host(mut request: Request, next: Next) -> axum::response::Response {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next();
    if hosts.next().is_some() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(authority) = request.uri().authority() {
        let Ok(value) = HeaderValue::from_str(authority.as_str()) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if host.is_some_and(|h| !h.as_bytes().eq_ignore_ascii_case(value.as_bytes())) {
            return StatusCode::BAD_REQUEST.into_response();
        }
        request.headers_mut().insert(header::HOST, value);
    }
    next.run(request).await
}

/// Build the application independently of listener ownership.
fn router(state: WebState) -> Router {
    let actual_port = state.actual_port;
    let allow_lan_access = state.allow_lan_access;
    let api_routes = business_routes()
        .merge(maa::routes())
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn_with_state(
            state.clone(),
            session::require,
        ))
        .route("/session/pair", post(session::login))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            enforce_api_origin,
        ))
        .with_state(state);

    // 主路由：API + 静态前端页面
    let mut app: Router = Router::new().nest("/api", api_routes);


    // release 构建：优先从基础目录（默认 exe 同目录，可被无头宿主 --base-dir 覆盖）的 dist/
    // 提供前端页面（方便热更新前端），否则使用编译时内嵌的前端资源
    #[cfg(not(debug_assertions))]
    {
        let external_dist = maapetit_storage::get_exe_directory()
            .ok()
            .map(|dir| dir.join("dist"))
            .filter(|dir| dir.exists());

        if let Some(dist_dir) = external_dist {
            log::info!("Web server: serving static files from {:?}", dist_dir);
            app = app.fallback_service(
                tower_http::services::ServeDir::new(&dist_dir)
                    .append_index_html_on_directories(true)
                    .fallback(tower_http::services::ServeFile::new(
                        dist_dir.join("index.html"),
                    )),
            );
        } else {
            log::info!("Web server: serving embedded frontend assets");
            app = app.fallback(frontend::serve_embedded);
        }
    }

    // 仅允许 Tauri WebView、本机同端口（及 debug 模式 Vite 1420）和开启局域网访问时的私网同端口来源。
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin, parts| {
            is_allowed_origin_value(origin, &parts.headers, actual_port, allow_lan_access)
        }))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::AUTHORIZATION]);

    app.layer(cors).layer(middleware::from_fn(normalize_host))
}

/// GET /api/system/is-elevated
/// 返回当前进程是否以管理员权限运行
async fn handle_is_elevated() -> impl IntoResponse {
    Json(serde_json::json!({
        "elevated": maapetit_core::is_elevated(),
    }))
    .into_response()
}

#[cfg(all(test, windows))]
mod listener_lifecycle_tests {
    use super::*;

    #[test]
    fn bound_listener_is_not_inherited_by_spawned_child_process() {
        use std::os::windows::io::AsRawSocket;
        use std::process::{Command, Stdio};
        use windows::Win32::Foundation::{GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("build tokio runtime");

        let (port, mut child) = rt.block_on(async {
            let addr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
            let listener = bind_non_inheritable_listener(addr).expect("bind listener");
            let port = listener.local_addr().expect("local addr").port();

            let mut listener_flags: u32 = 0;
            unsafe {
                GetHandleInformation(
                    HANDLE(listener.as_raw_socket() as *mut std::ffi::c_void),
                    &mut listener_flags,
                )
                .expect("GetHandleInformation on listener");
            }
            assert_eq!(
                listener_flags & HANDLE_FLAG_INHERIT.0,
                0,
                "listening socket must not be inheritable"
            );

            // Also verify an accepted socket inherits non-inheritability.
            let client_fut = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port));
            let accept_fut = listener.accept();
            let (client_res, accept_res) = tokio::join!(client_fut, accept_fut);
            let _client = client_res.expect("connect to listener");
            let (server_stream, _) = accept_res.expect("accept client");
            let mut accepted_flags: u32 = 0;
            unsafe {
                GetHandleInformation(
                    HANDLE(server_stream.as_raw_socket() as *mut std::ffi::c_void),
                    &mut accepted_flags,
                )
                .expect("GetHandleInformation on accepted socket");
            }
            assert_eq!(
                accepted_flags & HANDLE_FLAG_INHERIT.0,
                0,
                "accepted socket must not be inheritable"
            );
            drop(server_stream);
            drop(_client);

            // Spawn a child with piped stdio (forces bInheritHandles = TRUE on Windows)
            // while the listener is open, then drop the listener while the child is alive.
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let child = Command::new("cmd.exe")
                .args(["/c", "ping -n 6 127.0.0.1 >nul"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn child process");

            drop(listener);
            (port, child)
        });

        // While the child process is still running, the exact same port must be immediately
        // re-bindable. If the child had inherited the socket handle, this bind would fail
        // with AddrInUse.
        let rebind_result = rt.block_on(async {
            bind_non_inheritable_listener(SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), port))
        });

        let _ = child.kill();
        let _ = child.wait();

        assert!(
            rebind_result.is_ok(),
            "port {} stayed occupied while child process was alive: {:?}",
            port,
            rebind_result.err()
        );
    }
}

#[cfg(test)]
mod security_hardening_tests {
    use super::*;

    #[test]
    fn origin_allowlist_accepts_tauri_and_loopback_and_rejects_external() {
        for origin in [
            "tauri://localhost",
            "http://tauri.localhost",
            "https://tauri.localhost",
            "http://127.0.0.1:12701",
            "http://localhost:12701",
            "http://[::1]:12701",
        ] {
            assert!(
                is_allowed_origin(origin, Some("127.0.0.1:12701"), 12701, false),
                "expected allowed origin: {}",
                origin
            );
        }

        for origin in [
            "https://evil.example",
            "http://evil.example:12701",
            "http://localhost.evil:12701",
            "http://127.0.0.1:9999",
            "null",
            "file://",
            "javascript:alert(1)",
            "http://192.168.1.20:12701",
        ] {
            assert!(
                !is_allowed_origin(origin, Some("127.0.0.1:12701"), 12701, false),
                "expected rejected origin: {}",
                origin
            );
        }
    }

    #[test]
    fn lan_requires_opt_in_and_matching_private_origin() {
        assert!(!is_allowed_origin(
            "http://192.168.1.50:12701",
            Some("192.168.1.50:12701"),
            12701,
            false
        ));
        assert!(is_allowed_origin(
            "http://192.168.1.50:12701",
            Some("192.168.1.50:12701"),
            12701,
            true
        ));
        assert!(!is_allowed_origin(
            "http://100.88.12.3:12701",
            Some("100.88.12.3:12701"),
            12701,
            true
        ));
        // Mismatched Host header or public IP / public domain must still be rejected
        assert!(!is_allowed_origin(
            "http://192.168.1.50:12701",
            Some("192.168.1.99:12701"),
            12701,
            true
        ));
        assert!(!is_allowed_origin(
            "http://8.8.8.8:12701",
            Some("8.8.8.8:12701"),
            12701,
            true
        ));
        assert!(!is_allowed_origin(
            "https://evil.example:12701",
            Some("evil.example:12701"),
            12701,
            true
        ));
    }

    #[test]
    fn api_origin_guard_blocks_cross_site_simple_post_without_origin() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:12701".parse().unwrap());
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());

        assert!(!is_api_request_origin_allowed(
            &Method::POST,
            &headers,
            12701,
            false
        ));
        assert!(!is_api_request_origin_allowed(
            &Method::PUT,
            &headers,
            12701,
            false
        ));
        // Non-CORS <img> GET from Tauri WebView without Origin stays compatible
        assert!(is_api_request_origin_allowed(
            &Method::GET,
            &headers,
            12701,
            false
        ));

        // Disallowed Origin on GET is still rejected
        headers.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
        assert!(!is_api_request_origin_allowed(
            &Method::GET,
            &headers,
            12701,
            false
        ));
    }


}
