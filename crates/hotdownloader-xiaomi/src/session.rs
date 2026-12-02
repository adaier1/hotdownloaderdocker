//! 登录态的保存与续期。
//!
//! 凭据只落 `data/private/xiaomi.json`（0600，原子替换），不进日志、不进接口响应；
//! 页面只看得到打码后的小米 ID。serviceToken 假定 12 小时有效，提前 2 小时续期。

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::client::{mask_user_id, now_millis, Client, Error, ErrorKind};
use crate::devices::{self, Speaker, SyncReport};

/// 距离上次换取超过这个时间就续期（serviceToken 假定 12 小时，留 2 小时余量）。
const RENEW_AFTER_MS: u64 = 10 * 3600 * 1000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub user_id: String,
    pub c_user_id: String,
    /// 长期凭据：换 serviceToken 用，等价于「这台设备被允许登录」。
    pub pass_token: String,
    pub device_id: String,
    /// 短期凭据：调 Mina（音箱）接口用。
    pub service_token: String,
    pub ssecurity: String,
    /// Unix 毫秒时间戳。
    pub obtained_at: u64,
    pub linked_at: u64,
}

struct Inner {
    session: Option<Session>,
    /// passToken 被拒，需要重新扫码。
    relink: bool,
    last_sync: Option<SyncReport>,
}

pub struct SessionStore {
    path: PathBuf,
    client: Client,
    inner: RwLock<Inner>,
}

impl SessionStore {
    /// 读已有的登录文件。文件损坏时标记为需要重新关联，而不是直接崩掉。
    pub fn load(client: Client, path: PathBuf) -> Self {
        let existed = path.exists();
        let session = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Session>(&raw).ok())
            .filter(|session| !session.pass_token.is_empty() && !session.user_id.is_empty());
        if session.is_none() && existed {
            log::warn!("[插件] 小米登录文件读不出来，需要重新关联");
        }
        Self {
            path,
            client,
            inner: RwLock::new(Inner {
                relink: session.is_none() && existed,
                session,
                last_sync: None,
            }),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn session(&self) -> Option<Session> {
        self.inner.read().ok().and_then(|inner| inner.session.clone())
    }

    pub fn last_sync(&self) -> Option<SyncReport> {
        self.inner.read().ok().and_then(|inner| inner.last_sync.clone())
    }

    /// 给前端的账号状态，不含任何令牌。
    pub fn status_json(&self) -> Value {
        let inner = match self.inner.read() {
            Ok(inner) => inner,
            Err(_) => return json!({ "linked": false }),
        };
        match inner.session.as_ref() {
            Some(session) => json!({
                "linked": true,
                "userId": mask_user_id(&session.user_id),
                "linkedAt": session.linked_at,
                "tokenObtainedAt": session.obtained_at,
                "relinkRequired": inner.relink,
                "lastSync": inner.last_sync,
            }),
            None => json!({
                "linked": false,
                "relinkRequired": inner.relink,
                "lastSync": inner.last_sync,
            }),
        }
    }

    /// 用新拿到的 passToken 完成关联：换 serviceToken、落盘、立刻同步一次音箱。
    pub async fn link(&self, session: Session) -> Result<SyncReport, Error> {
        let mut session = session;
        session.linked_at = now_millis();
        let linked = self.client.exchange(&session).await?;
        self.save(&linked)
            .map_err(|error| Error::new(ErrorKind::Protocol, format!("保存小米凭据失败: {error}")))?;
        if let Ok(mut inner) = self.inner.write() {
            inner.session = Some(linked);
            inner.relink = false;
        }
        log::info!("[插件] 小米账号已关联：{}", mask_user_id(&session.user_id));
        Ok(self.sync().await)
    }

    /// 读一次音箱列表；令牌快过期或已被拒时先续期，401 时再续一次。
    pub async fn sync(&self) -> SyncReport {
        let Some(session) = self.session() else {
            return SyncReport::failed(
                &Error::new(ErrorKind::Auth, "尚未关联小米账号"),
                true,
            );
        };
        let relink = self.inner.read().map(|inner| inner.relink).unwrap_or(false);
        let mut session = session;
        if relink || session.obtained_at == 0 || now_millis().saturating_sub(session.obtained_at) > RENEW_AFTER_MS {
            match self.renew(&session).await {
                Ok(renewed) => session = renewed,
                Err(error) => {
                    let report = SyncReport::failed(&error, error.kind == ErrorKind::Auth);
                    self.remember(&report);
                    return report;
                }
            }
        }

        let result = match devices::list_any(&self.client, &session).await {
            Ok(result) => Ok(result),
            Err(error) if error.kind == ErrorKind::Auth => {
                // 令牌被拒就续一次；续期本身失败则明确要求重新关联。
                match self.renew(&session).await {
                    Ok(renewed) => {
                        session = renewed;
                        devices::list_any(&self.client, &session).await
                    }
                    Err(renew_error) => Err(renew_error),
                }
            }
            Err(error) => Err(error),
        };

        let report = match result {
            Ok((speakers, _variant)) if speakers.is_empty() => SyncReport::empty(),
            Ok((speakers, variant)) => SyncReport::ok(speakers.len(), variant),
            Err(error) => SyncReport::failed(&error, error.kind == ErrorKind::Auth),
        };
        self.remember(&report);
        report
    }

    /// 读音箱列表（返回设备本身，供上层与本地模式合并）。
    pub async fn speakers(&self) -> Result<Vec<Speaker>, SyncReport> {
        let reported = self.last_sync();
        if let Some(report) = reported {
            if report.outcome == "relinkRequired" {
                return Err(report);
            }
        }
        let Some(session) = self.session() else {
            return Err(SyncReport::failed(
                &Error::new(ErrorKind::Auth, "尚未关联小米账号"),
                true,
            ));
        };
        match devices::list_any(&self.client, &session).await {
            Ok((speakers, _)) => Ok(speakers),
            Err(error) => Err(SyncReport::failed(&error, error.kind == ErrorKind::Auth)),
        }
    }

    /// 读一台音箱最近的对话记录，令牌被拒时续期一次再试。
    ///
    /// 对话接口是语音点歌的唯一信号源，调用频率由上层控制，这里不做节流。
    pub async fn conversations(
        &self,
        device_id: &str,
        hardware: &str,
        limit: u32,
    ) -> Result<Vec<crate::Conversation>, Error> {
        let Some(session) = self.session() else {
            return Err(Error::new(ErrorKind::Auth, "尚未关联小米账号"));
        };
        let first = crate::conversations::conversations(
            &self.client,
            &session,
            device_id,
            hardware,
            limit,
        )
        .await;
        match first {
            Err(error) if error.kind == ErrorKind::Auth => {
                let renewed = self.renew(&session).await?;
                crate::conversations::conversations(
                    &self.client,
                    &renewed,
                    device_id,
                    hardware,
                    limit,
                )
                .await
            }
            other => other,
        }
    }

    pub fn unlink(&self) -> Result<(), String> {
        if let Ok(mut inner) = self.inner.write() {
            inner.session = None;
            inner.relink = false;
            inner.last_sync = None;
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("删除小米凭据失败: {error}")),
        }
    }

    pub(crate) async fn renew(&self, session: &Session) -> Result<Session, Error> {
        let renewed = self.client.exchange(session).await?;
        // 存不上也不能让接下来的请求失败：内存里的新令牌仍然有效。
        if let Err(error) = self.save(&renewed) {
            log::warn!("[插件] 小米续期后保存失败：{error}");
        }
        let relink = false;
        if let Ok(mut inner) = self.inner.write() {
            inner.session = Some(renewed.clone());
            inner.relink = relink;
        }
        log::info!("[插件] 小米 serviceToken 已续期");
        Ok(renewed)
    }

    fn remember(&self, report: &SyncReport) {
        if let Ok(mut inner) = self.inner.write() {
            inner.last_sync = Some(report.clone());
            if report.outcome == "relinkRequired" {
                inner.relink = true;
            }
        }
    }

    fn save(&self, session: &Session) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("创建目录失败: {error}"))?;
            restrict(parent, 0o700);
        }
        let raw = serde_json::to_vec_pretty(session).map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, raw).map_err(|error| format!("写入凭据失败: {error}"))?;
        restrict(&temporary, 0o600);
        std::fs::rename(&temporary, &self.path).map_err(|error| format!("保存凭据失败: {error}"))
    }
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn restrict(_path: &Path, _mode: u32) {
    // Windows 上没有 POSIX 权限位，靠数据目录本身的可访问性控制。
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (SessionStore, PathBuf) {
        let root = std::env::temp_dir().join(format!("hdx-{}", now_millis()));
        let client = Client::new().unwrap();
        (SessionStore::load(client, root.join("xiaomi.json")), root)
    }

    #[test]
    fn missing_file_means_not_linked() {
        let (store, root) = store();
        let status = store.status_json();
        assert_eq!(status["linked"], false);
        assert_eq!(status["relinkRequired"], false);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn round_trips_credentials_and_masks_user_id() {
        let (store, root) = store();
        let session = Session {
            user_id: "1234567890".into(),
            pass_token: "pt".into(),
            device_id: "d".into(),
            service_token: "st".into(),
            obtained_at: 1,
            linked_at: 2,
            ..Default::default()
        };
        store.save(&session).unwrap();
        let reloaded = SessionStore::load(Client::new().unwrap(), store.path.clone());
        assert!(reloaded.session().is_some());
        let status = reloaded.status_json();
        assert_eq!(status["userId"], "12****90");
        // 令牌绝不能出现在给前端的结构里。
        assert!(status.get("passToken").is_none());
        assert!(status.get("serviceToken").is_none());

        reloaded.unlink().unwrap();
        assert!(reloaded.session().is_none());
        assert!(!store.path.exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
