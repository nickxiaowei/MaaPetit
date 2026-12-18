//! Keep tokens in the OS vault. The UI stores only an opaque binding reference.
use super::{NotificationConfig, QqBindPollResult};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool,Ordering};

const LEGACY: &str = "offline-qq-v1:MaaPetit-Offline";
static DESKTOP: AtomicBool = AtomicBool::new(false);
pub fn initialize() { DESKTOP.store(true, Ordering::Release); }
pub fn active() -> bool { DESKTOP.load(Ordering::Acquire) }

fn account(key: &str) -> Option<String> {
    if key == "offline-v1" { return Some(LEGACY.into()); }
    let token = key.strip_prefix("qq-v2-")?;
    (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("offline-{key}:MaaPetit-Offline"))
}

pub fn legacy() -> Result<Value,String> {
    let Some(raw) = maapetit_credentials::get(LEGACY)? else {return Ok(Value::Null)};
    let data: Value = serde_json::from_str(&raw).map_err(|_| "旧 QQ 凭据无法读取")?;
    if !data["binding"].is_object() {return Ok(Value::Null)}
    Ok(json!({"enabled":data["enabled"]==true,"minutes":data["minutes"]}))
}

pub fn forget(key: &str) -> Result<(),String> {
    maapetit_credentials::delete(&account(key).ok_or("无效的 QQ 绑定")?)
}

pub fn protect(mut result: QqBindPollResult) -> Result<QqBindPollResult,String> {
    if result.app_secret.is_some() {
        let mut bytes = [0;16];
        getrandom::getrandom(&mut bytes).map_err(|_| "无法生成绑定标识")?;
        let key = format!("qq-v2-{:032x}", u128::from_be_bytes(bytes));
        let binding = json!({"binding":{"app":result.app_id,"secret":result.app_secret,"recipient":result.user_openid}});
        maapetit_credentials::set(&account(&key).unwrap(), &binding.to_string())?;
        result.app_id = Some(key);
        result.app_secret = Some("vault".into());
        result.user_openid = Some("vault".into());
    }
    Ok(result)
}

pub(super) fn resolve(config: &NotificationConfig) -> Option<NotificationConfig> {
    if !active() {return None}
    let key = account(config.app_id.as_deref()?)?;
    let data: Value = serde_json::from_str(&maapetit_credentials::get(&key).ok()??).ok()?;
    let binding = &data["binding"];
    let mut target = config.clone();
    target.app_id = Some(binding["app"].as_str()?.into());
    target.app_secret = Some(binding["secret"].as_str()?.into());
    target.user_openid = Some(binding["recipient"].as_str()?.into());
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_are_confined_to_qq_accounts() {
        assert!(account("offline-v1").is_some());
        assert!(account("qq-v2-0123456789abcdef0123456789abcdef").is_some());
        assert!(account("offline-qq-v1:MaaPetit-Offline").is_none());
        assert!(account("qq-v2-../other").is_none());
    }
}
