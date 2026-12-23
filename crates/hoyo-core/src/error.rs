use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("IO 错误 ({path}): {source}")]
    IoPath {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("网络请求失败: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON 解析失败: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML 配置解析失败: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("TOML 配置序列化失败: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("Protobuf 解析失败: {0}")]
    Protobuf(#[from] prost::DecodeError),

    #[error("API 返回错误 (code={code}): {message}")]
    Api { code: i64, message: String },

    #[error("未找到 umu-run，请先安装 umu-launcher（暂不支持直接调用 Wine）")]
    UmuNotFound,

    #[error("未找到可用的 Proton：{0}")]
    ProtonNotFound(String),

    #[error("指定的 Proton 路径无效: {0}")]
    InvalidProton(PathBuf),

    #[error("未找到游戏安装目录或可执行文件: {0}")]
    GameNotInstalled(PathBuf),

    #[error("未找到远程资源: {0}")]
    RemoteNotFound(String),

    #[error("MD5 校验失败 ({item}): 期望 {expected}, 实际 {actual}")]
    ChecksumMismatch {
        item: String,
        expected: String,
        actual: String,
    },

    #[error("{0} 不支持合并储存或国服/国际服一键切换（国服与国际服版本不同步）")]
    RegionSwitchUnsupported(String),

    #[error("无法切换区服：国服版本 ({cn}) 与国际服版本 ({global}) 当前不一致")]
    RegionVersionMismatch { cn: String, global: String },

    #[error("解压失败: {0}")]
    ExtractFailed(String),

    #[error("操作已取消")]
    Cancelled,

    #[error("{0}")]
    UnsupportedOperation(String),

    #[error("模块配置无效 ({source_name}): {message}")]
    InvalidModuleConfig {
        source_name: String,
        message: String,
    },

    #[error("{0}")]
    Other(String),
}

impl CoreError {
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::IoPath {
            path: path.into(),
            source,
        }
    }
}
