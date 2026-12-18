//! Host-owned listener and shutdown.
use super::*;
use std::io;
use tokio::{net::TcpListener, task::JoinHandle};

/// Listen preferences before resolving host-specific policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebSettings {
    /// Desktop opt-in or daemon default.
    pub enabled: bool,
    /// Preferred nonzero port.
    pub port: u16,
    /// Requested network scope.
    pub allow_lan: bool,
}
impl WebSettings {
    /// Parse preferences shared by both hosts.
    pub fn desktop(config: &serde_json::Value) -> Self {
        let settings = &config["settings"];
        Self {
            enabled: settings["offlineWebEnabled"] == true,
            port: settings["webServerPort"]
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .filter(|&v| v != 0)
                .unwrap_or(DEFAULT_PORT),
            allow_lan: settings["offlineLanHttp"] == true && settings["offlineWebEnabled"] == true,
        }
    }
}

/// A bound listener with a fully configured application.
pub struct WebServer {
    restart: Arc<tokio::sync::Notify>,
    pub(super) sessions: Arc<session::Sessions>,
    lan: Vec<(LanAddress, TcpListener)>,
    pub(super) listener: TcpListener,
    pub(super) router: Router,
    pub(super) address: SocketAddr,
}

impl WebServer {
    /// A successful return guarantees the port was acquired.
    pub async fn bind(
        settings: WebSettings,
        fallback: bool,
        app_config: Arc<AppConfigState>,
        maa_state: Arc<MaaState>,
        events: Arc<EventBus>,
    ) -> io::Result<Self> {
        if !settings.enabled || settings.port == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "disabled listener or zero port",
            ));
        }
        let ip = Ipv4Addr::LOCALHOST;
        let mut port = settings.port;
        let end = if fallback {
            port.saturating_add(MAX_PORT_ATTEMPTS - 1)
        } else {
            port
        };
        let listener = loop {
            match bind_non_inheritable_listener(SocketAddr::from((ip, port))) {
                Ok(listener) => break listener,
                Err(e) if e.kind() == io::ErrorKind::AddrInUse && port < end => port += 1,
                Err(e) => return Err(io::Error::new(e.kind(), format!("bind {ip}:{port}: {e}"))),
            }
        };
        let address = listener.local_addr()?;
        // Keep loopback. Bind only explicit RFC1918 addresses, never a wildcard.
        let mut lan = Vec::new();
        if settings.allow_lan {
            for (name, network) in &sysinfo::Networks::new_with_refreshed_list() {
                for net in network.ip_networks() {
                    let std::net::IpAddr::V4(ip) = net.addr else { continue };
                    if !ip.is_private() { continue; }
                    match bind_non_inheritable_listener(SocketAddr::from((ip, address.port()))) {
                        Ok(socket) => lan.push((LanAddress { ip, name: name.clone() }, socket)),
                        Err(e) => log::warn!("Cannot bind LAN interface {name}: {e}"),
                    }
                }
            }
        }
        let sessions = Arc::new(session::Sessions::open(app_config.data().join("config/web-devices.json"))?);
        let restart = Arc::new(tokio::sync::Notify::new());
        let router = router(WebState {
            sessions: sessions.clone(),
            app_config,
            maa_state,
            events,
            actual_port: address.port(),
            allow_lan_access: !lan.is_empty(),
        });
        log::info!("Web server listening on {address}");
        Ok(Self {
            restart,
            sessions,
            lan,
            listener,
            router,
            address,
        })
    }

    /// Start the server on the current runtime.
    pub fn spawn(self) -> ServerHandle {
        let address = self.address;
        let lan_addresses = self.lan.iter().map(|(addr, _)| addr.clone()).collect();
        let task = tokio::spawn(async move {
            let mut workers = tokio::task::JoinSet::new();
            for (_, listener) in self.lan {
                let router = self.router.clone().layer(middleware::from_fn(private_peer));
                workers.spawn(async move {
                    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await
                });
            }
            axum::serve(self.listener, self.router).await
        });
        ServerHandle {
            lan_addresses,
            restart: self.restart,
            address,
            task,
            sessions: self.sessions,
        }
    }
}

async fn private_peer(
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> axum::response::Response {
    if !matches!(peer.ip(), std::net::IpAddr::V4(ip) if ip.is_private()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

/// Owns the serving task. Dropping the handle stops accepting requests.
pub struct ServerHandle {
    pub(super) lan_addresses: Vec<LanAddress>,
    restart: Arc<tokio::sync::Notify>,
    sessions: Arc<session::Sessions>,
    /// Actual bound address, including fallback.
    address: SocketAddr,
    /// Serving task retained until joined.
    task: JoinHandle<io::Result<()>>,
}
impl ServerHandle {
    /// A successful host-controlled installation requests an orderly relaunch.
    pub fn restart_requested(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let restart = self.restart.clone();
        async move { restart.notified().await }
    }
    /// List connected clients without their authentication credentials.
    pub fn sessions(&self) -> super::SessionSnapshot {
        self.sessions.list(None)
    }
    /// Disconnect a device by its public identifier.
    pub fn revoke(&self, id: &str) -> io::Result<()> {
        self.sessions.revoke(id)
    }
    /// Show only through local IPC or the controlling terminal.
    pub fn pair(&self) -> String {
        self.sessions.issue()
    }
    /// Rotate after redemption or expiry without blocking the serving task.
    pub async fn serve_terminal(&mut self, mut display: impl FnMut(String)) -> io::Result<()> {
        let port = self.address.port();
        eprintln!("MaaPetit Web: http://127.0.0.1:{port}/");
        loop {
            display(self.pair());
            tokio::select! {
                result=&mut self.task=>return result.map_err(io::Error::other)?,
                ()=self.sessions.redeemed.notified()=>{},
                ()=tokio::time::sleep(std::time::Duration::from_secs(600))=>{},
            }
        }
    }
    /// Only report an active listener.
    pub fn listener(&self) -> Option<(u16, bool)> {
        (!self.task.is_finished())
            .then_some((self.address.port(), !self.lan_addresses.is_empty()))
    }
    /// Release the socket before the host restarts.
    pub async fn stop(mut self) -> io::Result<()> {
        self.sessions.close();
        self.task.abort();
        match (&mut self.task).await {
            Err(err) if err.is_cancelled() => Ok(()),
            Err(err) => Err(io::Error::other(err)),
            Ok(result) => result,
        }
    }
}
impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.sessions.close();
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_ignores_legacy_web_and_lan_settings() {
        let mut config = serde_json::json!({"settings": {
            "webServerEnabled": true,
            "allowLanAccess": true
        }});
        assert!(!WebSettings::desktop(&config).allow_lan);
        config["settings"]["allowLanHttp"] = true.into();
        assert!(!WebSettings::desktop(&config).enabled);
        config["settings"]["offlineWebEnabled"] = true.into();
        assert!(WebSettings::desktop(&config).enabled);
        assert!(!WebSettings::desktop(&config).allow_lan);
        config["settings"]["offlineLanHttp"] = true.into();
        assert!(WebSettings::desktop(&config).allow_lan);
        config["settings"]["offlineWebEnabled"] = false.into();
        assert!(!WebSettings::desktop(&config).allow_lan);
    }

    #[tokio::test]
    async fn lifecycle_shutdown_releases_listener_immediately() {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let listener = bind_non_inheritable_listener(addr).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = WebServer {
            restart: Arc::default(),
            lan: Vec::new(),
            listener,
            router: Router::new(),
            address: addr,
            sessions: Arc::default(),
        }
        .spawn();
        assert!(bind_non_inheritable_listener(addr).is_err());
        handle.stop().await.unwrap();
        bind_non_inheritable_listener(addr).unwrap();
    }
}
