//! Desktop-only, opt-in QQ private messages. No generic URL or message IPC.
use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{LazyLock, Mutex, MutexGuard, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant},
};
use tokio::sync::watch;

mod reports;
pub(crate) use reports::{Progress, finished};

const ACCOUNT: &str = "offline-qq-v1:MaaPetit-Offline";
const CREATE: &str = "https://q.qq.com/lite/create_bind_task";
const POLL: &str = "https://q.qq.com/lite/poll_bind_result";
const TOKEN: &str = "https://bots.qq.com/app/getAppAccessToken";
const MESSAGES: &str = "https://api.sgroup.qq.com/v2/users/";
const STORE_ERROR: &str = "无法访问系统凭据库，请检查 Windows 凭据管理器";
const DISABLED: &str = "QQ 通知已关闭或设置已更改";
const INVALID: &str = "QQ 返回的数据无效";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize)]
struct Binding {
    app: String,
    secret: String,
    recipient: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    enabled: bool,
    minutes: u16,
    binding: Option<Binding>,
}

struct Pending {
    session: String,
    task: String,
    key: [u8; 32],
    created: Instant,
}

struct State {
    settings: Settings,
    pending: Option<Pending>,
    last: Option<String>,
}

static STATE: LazyLock<Mutex<Result<State>>> = LazyLock::new(|| Mutex::new(Err(DISABLED.into())));
static REVISION: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(0).0);
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Only the desktop host initializes the channel. A daemon never reads its credentials.
pub fn initialize() {
    let stored = maapetit_credentials::get(ACCOUNT).map_err(|_| STORE_ERROR.to_owned())
        .and_then(|raw| match raw {
            None => Ok(Settings { enabled: false, minutes: 30, binding: None }),
            Some(raw) => serde_json::from_str::<Settings>(&raw).ok()
                .filter(|s| (1..=1440).contains(&s.minutes)).ok_or_else(|| STORE_ERROR.to_owned()),
        });
    if let Ok(mut state) = STATE.lock() {
        *state = stored.map(|settings| State { settings, pending: None, last: None });
    }
}

fn lock() -> Result<MutexGuard<'static, Result<State>>> {
    STATE.lock().map_err(|_| STORE_ERROR.to_owned())
}

impl State {
    fn status(&self) -> Value {
        json!({"enabled": self.settings.enabled, "minutes": self.settings.minutes,
            "bound": self.settings.binding.is_some(), "last": self.last})
    }

    fn save(&mut self, next: Settings) -> Result<Value> {
        let serialized = serde_json::to_string(&next).map_err(|_| STORE_ERROR)?;
        maapetit_credentials::set(ACCOUNT, &serialized).map_err(|_| STORE_ERROR)?;
        self.settings = next;
        self.pending = None;
        self.last = None;
        REVISION.send_modify(|v| *v = v.wrapping_add(1));
        Ok(self.status())
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Status,
    Configure { enabled: bool, minutes: u16 },
    Start,
    Poll { session: String },
    Cancel,
    Test,
    Unbind,
}

pub async fn control(action: Action) -> Result<Value> {
    match action {
        Action::Start => start().await,
        Action::Poll { session } => poll(session).await,
        Action::Test => {
            deliver("MaaPetit · QQ 私聊通知测试成功".into()).await?;
            Ok(lock()?.as_ref().map_err(Clone::clone)?.status())
        }
        local => {
            let mut guard = lock()?;
            let state = guard.as_mut().map_err(|e| e.clone())?;
            match local {
                Action::Configure { enabled, minutes } => {
                    if !(1..=1440).contains(&minutes) {
                        return Err("请输入 1 至 1440 分钟".into());
                    }
                    state.save(Settings { enabled, minutes, binding: state.settings.binding.clone() })
                }
                Action::Unbind => state.save(Settings {
                    enabled: false, minutes: state.settings.minutes, binding: None,
                }),
                Action::Cancel => {
                    state.pending = None;
                    Ok(state.status())
                }
                Action::Status => Ok(state.status()),
                _ => unreachable!(),
            }
        }
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .user_agent("MaaPetit QQ Official Bot")
        .build().map_err(|_| "QQ 安全连接初始化失败".into())
}

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

async fn response(request: reqwest::RequestBuilder) -> Result<Value> {
    let mut reply = request.send().await.map_err(|_| "连接 QQ 失败，请检查网络")?;
    let status = reply.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(|_| INVALID)? {
        if bytes.len() + chunk.len() > 65536 { return Err(INVALID.into()); }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    let code = ["code","retcode","errcode","errno"].iter()
        .filter_map(|key| value.get(*key))
        .map(|v| number(v).unwrap_or(-1))
        .find(|code| *code != 0).unwrap_or(0);
    if code == 40054004 { return Err("请先在手机 QQ 添加该机器人为好友".into()); }
    if !status.is_success() || code != 0 {
        return Err(format!("QQ 请求失败（HTTP {}，错误码 {code}）", status.as_u16()));
    }
    Ok(value)
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key].as_str().map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| INVALID.into())
}

fn session_matches(state: &State, session: &str) -> Result<()> {
    if !state.settings.enabled || !state.pending.as_ref().is_some_and(|p|
        p.session == session && p.created.elapsed() < Duration::from_secs(300)) {
        return Err("二维码已失效，请重新绑定".into());
    }
    Ok(())
}

async fn start() -> Result<Value> {
    let session = uuid::Uuid::new_v4().to_string();
    let mut key = [0u8; 32];
    getrandom::getrandom(&mut key).map_err(|_| "绑定密钥生成失败")?;
    let mut changed = REVISION.subscribe();
    {
        let mut guard = lock()?;
        let state = guard.as_mut().map_err(|e| e.clone())?;
        if !state.settings.enabled { return Err(DISABLED.into()); }
        if state.settings.binding.is_some() { return Err("请先解除已有绑定".into()); }
        state.pending = Some(Pending { session: session.clone(), key, task: String::new(), created: Instant::now() });
    }
    let reply = tokio::select! {
        biased;
        _ = changed.changed() => return Err(DISABLED.into()),
        r = response(client()?.post(CREATE).json(&json!({"key":STANDARD.encode(key)}))) => r?,
    };
    let task = field(&reply["data"], "task_id")?;
    let url = format!("https://q.qq.com/qqbot/openclaw/connect.html?task_id={}&_wv=2", urlencoding::encode(task));
    let svg = qrcode::QrCode::new(url.as_bytes()).map_err(|_| INVALID)?
        .render::<qrcode::render::svg::Color>().min_dimensions(240, 240).build();
    let mut guard = lock()?;
    let state = guard.as_mut().map_err(|e| e.clone())?;
    session_matches(state, &session)?;
    state.pending.as_mut().ok_or(INVALID)?.task = task.into();
    Ok(json!({"session":session, "image":format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg))}))
}

fn decode(data: &Value, key: &[u8;32]) -> Result<Binding> {
    let raw = STANDARD.decode(field(data, "bot_encrypt_secret")?).map_err(|_| INVALID)?;
    if raw.len() <= 28 { return Err(INVALID.into()); }
    let bytes = Aes256Gcm::new(key.into()).decrypt(Nonce::from_slice(&raw[..12]), &raw[12..])
        .map_err(|_| "QQ 绑定密钥校验失败")?;
    let secret = String::from_utf8(bytes).map_err(|_| INVALID)?.trim().to_owned();
    let recipient = field(data,"user_openid")?;
    if secret.is_empty() || !recipient.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(INVALID.into());
    }
    Ok(Binding { app:field(data,"bot_appid")?.into(), secret, recipient:recipient.into() })
}

async fn poll(session: String) -> Result<Value> {
    let mut changed = REVISION.subscribe();
    let task = {
        let guard = lock()?;
        let state = guard.as_ref().map_err(Clone::clone)?;
        session_matches(state, &session)?;
        state.pending.as_ref().ok_or(INVALID)?.task.clone()
    };
    let reply = tokio::select! {
        biased;
        _ = changed.changed() => return Err(DISABLED.into()),
        r = response(client()?.post(POLL).json(&json!({"task_id":task}))) => r?,
    };
    let data = &reply["data"];
    let mut guard = lock()?;
    let state = guard.as_mut().map_err(|e| e.clone())?;
    session_matches(state, &session)?;
    match number(&data["status"]) {
        Some(2) => {
            let pending = state.pending.take().ok_or(INVALID)?;
            let binding = decode(data, &pending.key)?;
            state.save(Settings { binding:Some(binding), ..state.settings.clone() })
        }
        Some(3) => Err("二维码已过期，请重新绑定".into()),
        status => Ok(json!({"scanned": status == Some(1)})),
    }
}

async fn send(binding: Binding, message: String) -> Result<()> {
    let http = client()?;
    let auth = response(http.post(TOKEN).json(&json!({
        "appId":binding.app, "clientSecret":binding.secret,
    }))).await?;
    let token = field(&auth,"access_token")?;
    let seq = SEQ.fetch_add(1,Ordering::Relaxed) % u32::MAX as u64 + 1;
    let sent = response(http.post(format!("{MESSAGES}{}/messages",urlencoding::encode(&binding.recipient)))
        .header("Authorization",format!("QQBot {token}"))
        .header("X-Union-Appid", &binding.app)
        .json(&json!({"msg_type":0,"content":message,"msg_seq":seq}))).await?;
    if !sent["id"].is_u64() { field(&sent,"id")?; }
    Ok(())
}

async fn deliver(message: String) -> Result<()> {
    let mut changed = REVISION.subscribe();
    let binding = {
        let guard = lock()?;
        let state = guard.as_ref().map_err(Clone::clone)?;
        if !state.settings.enabled { return Err(DISABLED.into()); }
        state.settings.binding.clone().ok_or("请先扫码绑定 QQ")?
    };
    let result = tokio::select! {
        biased;
        _ = changed.changed() => return Err(DISABLED.into()),
        r = send(binding, message) => r,
    };
    let mut guard = lock()?;
    if !changed.has_changed().unwrap_or(true) {
        let state = guard.as_mut().map_err(|e| e.clone())?;
        state.last = Some(format!("{} {}", chrono::Local::now().format("%H:%M:%S"),
            result.as_ref().map(|_| "发送成功").unwrap_or_else(|e| e.as_str())));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arbitrary_destination_or_message_in_desktop_ipc() {
        for body in [
            json!({"action":"configure","enabled":true,"minutes":30,"url":"custom"}),
            json!({"action":"send","message":"custom"}),
            json!({"action":"poll","session":"x","recipient":"another"}),
        ] {
            assert!(serde_json::from_value::<Action>(body).is_err());
        }
    }

    #[test]
    fn pairing_is_authenticated_and_status_contains_no_credentials() {
        let key = [7u8;32];
        let iv = [3u8;12];
        let cipher = Aes256Gcm::new((&key).into());
        let bytes = cipher.encrypt(Nonce::from_slice(&iv), b"private-key".as_ref()).unwrap();
        let data = json!({"bot_appid":"private-app","user_openid":"private-id",
            "bot_encrypt_secret":STANDARD.encode([iv.as_slice(), &bytes].concat())});
        assert!(decode(&data,&[8u8;32]).is_err());
        let binding = decode(&data,&key).unwrap();
        assert_eq!(binding.secret, "private-key");
        let mut state = State {
            settings:Settings {enabled:true,minutes:30,binding:Some(binding)},
            pending:Some(Pending {session:"current".into(),task:"test".into(),key,created:Instant::now()}),
            last:None,
        };
        assert!(!state.status().to_string().contains("private-"));
        assert!(session_matches(&state,"old").is_err());
        assert!(session_matches(&state,"current").is_ok());
        state.settings.enabled=false;
        assert!(session_matches(&state,"current").is_err());
        state.settings.enabled=true;
        state.pending.as_mut().unwrap().created -= Duration::from_secs(301);
        assert!(session_matches(&state,"current").is_err());
    }
}
