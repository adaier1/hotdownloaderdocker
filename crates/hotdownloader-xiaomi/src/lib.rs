//! 小米音响。
//!
//! 只做三件事：扫码登录拿到 `passToken`、把它换成 Mina（小爱）能用的 `serviceToken`、
//! 读出账号下的音箱列表。推送与接管属于上层插件的职责。
//!
//! 接口序列参考 TrackFerry（MIT）`internal/xiaomi/client.go`，其上游是
//! songloft-plugin-miot 与 xiaomusic。小米这套不是公开接口，路径与参数都不能猜。

pub mod client;
pub mod conversations;
pub mod devices;
pub mod intent;
pub mod login;
pub mod session;
pub mod transport;

pub use client::{Client, Error, ErrorKind, RawResponse};
pub use conversations::{Conversation, CODE_HICCUP};
pub use intent::{Intent, Kind};
pub use devices::{Speaker, SyncReport};
pub use login::{PollOutcome, QrLogin};
pub use session::{Session, SessionStore};
pub use transport::{PlayStatus, OUR_AUDIO_ID};
