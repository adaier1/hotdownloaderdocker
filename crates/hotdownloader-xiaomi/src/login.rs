//! 扫码登录。
//!
//! 三步：向账号服务要一份登录参数，用参数换出二维码与长轮询地址，长轮询等用户在
//! 米家 App 里点「确认登录」。确认后拿到 `passToken`，交给上层换 `serviceToken`。

use std::time::Duration;

use serde_json::Value;

use crate::client::{
    js_code, js_str, new_device_id, now_millis, percent_encode, Client, Error, ErrorKind, ACCOUNT,
    QR_SID, SDK_VERSION,
};

/// 长轮询由服务端挂住，35 秒没有结果就是「还没扫」。
const POLL_TIMEOUT: Duration = Duration::from_secs(35);

/// 一次待确认的扫码登录。
#[derive(Clone, Debug)]
pub struct QrLogin {
    /// 给前端用的短句柄，只是本地标识，不参与小米的请求。
    pub id: String,
    /// 小米官方二维码图片地址；取不到时前端用 `login_url` 自己画。
    pub image_url: String,
    pub login_url: String,
    pub poll_url: String,
    pub device_id: String,
    /// Unix 毫秒时间戳。
    pub expires_at: u64,
}

#[derive(Debug, Clone)]
pub enum PollOutcome {
    /// 还没扫，或扫了没确认。
    Waiting,
    /// 二维码过期或被拒。
    Expired,
    /// 已确认，可以换令牌了。
    Confirmed {
        user_id: String,
        c_user_id: String,
        pass_token: String,
    },
}

impl Client {
    /// 申请一张新的登录二维码。
    pub async fn start_qr(&self) -> Result<QrLogin, Error> {
        let device_id = new_device_id();
        let cookies = [("sdkVersion", SDK_VERSION), ("deviceId", device_id.as_str())];
        let url = format!("{ACCOUNT}/pass/serviceLogin?sid={QR_SID}&_json=true");
        let response = self.get(&url, &cookies, &device_id).await?;
        let login = Self::account_json(&response.body)?;

        let sign = js_str(&login, "_sign");
        let qs = js_str(&login, "qs");
        let callback = js_str(&login, "callback");
        if sign.is_empty() || qs.is_empty() || callback.is_empty() {
            return Err(Error::with_code(
                ErrorKind::Protocol,
                js_code(&login),
                "账号服务没有返回登录参数",
            ));
        }

        let query = [
            ("_qrsize", "240".to_string()),
            ("qs", qs),
            ("sid", QR_SID.to_string()),
            ("_sign", sign),
            ("callback", callback),
            ("_json", "true".to_string()),
            ("_dc", now_millis().to_string()),
        ]
        .iter()
        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");

        let response = self
            .get(
                &format!("{ACCOUNT}/longPolling/loginUrl?{query}"),
                &cookies,
                &device_id,
            )
            .await?;
        let value = Self::account_json(&response.body)?;
        let code = js_code(&value);
        if code != 0 {
            return Err(Error::with_code(
                ErrorKind::Upstream,
                code,
                format!("申请二维码被拒：code {code} {}", js_str(&value, "desc")),
            ));
        }

        let poll_url = js_str(&value, "lp");
        let image_url = js_str(&value, "qr");
        let login_url = js_str(&value, "loginUrl");
        if poll_url.is_empty() || (image_url.is_empty() && login_url.is_empty()) {
            return Err(Error::new(
                ErrorKind::Protocol,
                "二维码响应缺少登录地址或长轮询地址",
            ));
        }
        // 超时时间以小米给的为准，异常值按 120 秒兜底。
        let timeout = js_str(&value, "timeout")
            .parse::<u64>()
            .ok()
            .filter(|seconds| *seconds > 0 && *seconds < 3600)
            .unwrap_or(120);

        Ok(QrLogin {
            id: device_id[..12].to_string(),
            image_url,
            login_url,
            poll_url,
            device_id,
            expires_at: now_millis() + timeout * 1000,
        })
    }

    /// 做一次长轮询。服务端会把请求挂住最多 35 秒，返回 `Waiting` 表示还没人扫。
    pub async fn poll_qr(&self, login: &QrLogin) -> Result<PollOutcome, Error> {
        let response = self
            .get_with_timeout(&login.poll_url, &[], &login.device_id, POLL_TIMEOUT)
            .await;
        let response = match response {
            Ok(response) => response,
            // 挂到超时属于正常等待；真正的网络故障要报出去。
            Err(error) if error.timed_out => return Ok(PollOutcome::Waiting),
            Err(error) => return Err(error),
        };
        if response.status == 403 {
            return Ok(PollOutcome::Expired);
        }
        if response.status >= 400 {
            return Err(Error::new(
                ErrorKind::Upstream,
                format!("长轮询返回 HTTP {}", response.status),
            ));
        }
        let value: Value = match Self::account_json(&response.body) {
            Ok(value) => value,
            // 保活用的空响应，继续等。
            Err(_) => return Ok(PollOutcome::Waiting),
        };
        let code = js_code(&value);
        if code != 0 {
            return Err(Error::with_code(
                ErrorKind::Upstream,
                code,
                format!("长轮询 code {code} {}", js_str(&value, "desc")),
            ));
        }
        let pass_token = js_str(&value, "passToken");
        let user_id = js_str(&value, "userId");
        if pass_token.is_empty() || user_id.is_empty() {
            return Ok(PollOutcome::Waiting);
        }
        Ok(PollOutcome::Confirmed {
            user_id,
            c_user_id: js_str(&value, "cUserId"),
            pass_token,
        })
    }

    /// 取官方二维码图片；失败时上层可以退回用 `login_url` 自己编码。
    pub async fn qr_image(&self, login: &QrLogin) -> Result<(Vec<u8>, String), Error> {
        if login.image_url.is_empty() {
            return Err(Error::new(ErrorKind::Protocol, "没有官方二维码地址"));
        }
        let response = self.get(&login.image_url, &[], &login.device_id).await?;
        if response.status != 200 || response.body.is_empty() {
            return Err(Error::new(
                ErrorKind::Upstream,
                format!("二维码图片返回 HTTP {}", response.status),
            ));
        }
        let content_type = if response.content_type.is_empty() {
            "image/png".to_string()
        } else {
            response.content_type.clone()
        };
        Ok((response.body, content_type))
    }
}
