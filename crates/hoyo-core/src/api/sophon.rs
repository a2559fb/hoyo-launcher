use prost::Message;
use serde::Deserialize;
use std::time::Duration;

use crate::api::hyp::{BranchDetail, HypEnvelope, de_u64_lenient, get_json_with_retry};
use crate::error::{CoreError, Result};
use crate::game::Region;

const MANIFEST_MAX_RETRIES: usize = 4;

/// 与线上 `protoc --decode_raw` 实测一致的 Sophon Manifest Protobuf 结构。
#[derive(Clone, PartialEq, Message)]
pub struct SophonManifestProto {
    #[prost(message, repeated, tag = "1")]
    pub assets: Vec<AssetProperty>,
}

#[derive(Clone, PartialEq, Message)]
pub struct AssetProperty {
    #[prost(string, tag = "1")]
    pub asset_name: String,
    #[prost(message, repeated, tag = "2")]
    pub asset_chunks: Vec<AssetChunk>,
    #[prost(int32, tag = "3")]
    pub asset_type: i32,
    #[prost(int64, tag = "4")]
    pub asset_size: i64,
    #[prost(string, tag = "5")]
    pub asset_hash_md5: String,
}

impl AssetProperty {
    pub fn is_directory(&self) -> bool {
        self.asset_type == 64
            || (self.asset_chunks.is_empty()
                && self.asset_size == 0
                && self.asset_hash_md5.is_empty())
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct AssetChunk {
    #[prost(string, tag = "1")]
    pub chunk_name: String,
    #[prost(string, tag = "2")]
    pub chunk_decompressed_hash_md5: String,
    #[prost(int64, tag = "3")]
    pub chunk_on_file_offset: i64,
    #[prost(int64, tag = "4")]
    pub chunk_size: i64,
    #[prost(int64, tag = "5")]
    pub chunk_size_decompressed: i64,
    #[prost(uint64, tag = "6")]
    pub chunk_decompressed_hash_xxh64: u64,
    #[prost(string, tag = "7")]
    pub chunk_hash_md5: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SophonBuild {
    pub build_id: Option<String>,
    pub tag: String,
    #[serde(default)]
    pub manifests: Vec<SophonManifestEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SophonManifestEntry {
    pub category_id: String,
    #[serde(default)]
    pub category_name: String,
    #[serde(default)]
    pub matching_field: String,
    pub manifest: SophonManifestMeta,
    pub chunk_download: SophonDownloadInfo,
    pub manifest_download: SophonDownloadInfo,
    #[serde(default)]
    pub stats: Option<SophonStats>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SophonManifestMeta {
    pub id: String,
    #[serde(default)]
    pub checksum: String,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub compressed_size: u64,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub uncompressed_size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SophonDownloadInfo {
    #[serde(default)]
    pub encryption: i32,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub compression: i32,
    pub url_prefix: String,
    #[serde(default)]
    pub url_suffix: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SophonStats {
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub compressed_size: u64,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub uncompressed_size: u64,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub file_count: u64,
    #[serde(default, deserialize_with = "de_u64_lenient")]
    pub chunk_count: u64,
}

pub fn join_url(prefix: &str, name: &str, suffix: &str) -> String {
    let base = prefix.trim_end_matches('/');
    let item = name.trim_start_matches('/');
    format!("{base}/{item}{suffix}")
}

pub async fn fetch_build(
    client: &reqwest::Client,
    region: Region,
    branch: &BranchDetail,
) -> Result<SophonBuild> {
    let url = format!("{}/getBuild", region.sophon_api_base());
    let env: HypEnvelope<SophonBuild> = get_json_with_retry(
        client,
        &url,
        &[
            ("branch", branch.branch.as_str()),
            ("package_id", branch.package_id.as_str()),
            ("password", branch.password.as_str()),
        ],
    )
    .await?;
    env.into_data()
}

pub async fn fetch_manifest_proto(
    client: &reqwest::Client,
    entry: &SophonManifestEntry,
) -> Result<SophonManifestProto> {
    let url = join_url(
        &entry.manifest_download.url_prefix,
        &entry.manifest.id,
        &entry.manifest_download.url_suffix,
    );
    let expected_compressed = entry.manifest.compressed_size;
    let force_zstd = entry.manifest_download.compression == 1;
    let mut last_err = None;

    for attempt in 0..MANIFEST_MAX_RETRIES {
        let fetched = match client.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.bytes().await {
                        Ok(b) => Ok(b),
                        Err(e) => Err((CoreError::Http(e), true)),
                    }
                } else {
                    let retryable = status.is_server_error() || status == 429 || status == 408;
                    Err((
                        CoreError::Api {
                            code: status.as_u16() as i64,
                            message: format!("下载清单失败 ({status}): {url}"),
                        },
                        retryable,
                    ))
                }
            }
            Err(e) => Err((CoreError::Http(e), true)),
        };

        let bytes = match fetched {
            Ok(b) => {
                if expected_compressed > 0 && b.len() as u64 != expected_compressed {
                    let err = CoreError::ExtractFailed(format!(
                        "清单 {} 下载不完整（{} / {} 字节）",
                        entry.manifest.id,
                        b.len(),
                        expected_compressed
                    ));
                    if attempt + 1 >= MANIFEST_MAX_RETRIES {
                        return Err(err);
                    }
                    tracing::warn!(
                        "清单下载不完整（第 {}/{} 次），将重试: {err}",
                        attempt + 1,
                        MANIFEST_MAX_RETRIES
                    );
                    last_err = Some(err);
                    tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
                    continue;
                }
                b
            }
            Err((err, retryable)) => {
                if !retryable || attempt + 1 >= MANIFEST_MAX_RETRIES {
                    return Err(err);
                }
                tracing::warn!(
                    "下载清单失败（第 {}/{} 次），将重试: {url} ({err})",
                    attempt + 1,
                    MANIFEST_MAX_RETRIES
                );
                last_err = Some(err);
                tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
                continue;
            }
        };

        let decode_res = tokio::task::spawn_blocking(move || -> Result<SophonManifestProto> {
            let decompressed = if force_zstd || is_zstd_magic(&bytes) {
                zstd::stream::decode_all(bytes.as_ref())
                    .map_err(|e| CoreError::ExtractFailed(format!("Manifest zstd 解压失败: {e}")))?
            } else {
                bytes.to_vec()
            };
            Ok(SophonManifestProto::decode(decompressed.as_slice())?)
        })
        .await
        .map_err(|e| CoreError::ExtractFailed(e.to_string()))?;

        match decode_res {
            Ok(proto) => return Ok(proto),
            Err(err) => {
                if attempt + 1 >= MANIFEST_MAX_RETRIES {
                    return Err(err);
                }
                tracing::warn!(
                    "解压/解析清单失败（第 {}/{} 次），将重试: {} ({err})",
                    attempt + 1,
                    MANIFEST_MAX_RETRIES,
                    entry.manifest.id
                );
                last_err = Some(err);
                tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
            }
        }
    }

    Err(last_err.unwrap_or_else(|| CoreError::Other(format!("下载清单失败: {url}"))))
}

fn is_zstd_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0..4] == [0x28, 0xB5, 0x2F, 0xFD]
}

const KNOWN_VOICE_LANGS: &[&str] = &["zh-cn", "en-us", "ja-jp", "ko-kr"];

fn matching_field_voice_lang(field: &str) -> Option<&'static str> {
    let lower = field.to_ascii_lowercase();
    KNOWN_VOICE_LANGS
        .iter()
        .find(|&&lang| {
            lower == lang
                || lower
                    .strip_prefix(lang)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
        .copied()
}

/// 始终包含主游戏资源 (`game`)，其余语音包（含绝区零 `ja-jp-10111` 等分章节语音）按所选语言过滤。
pub fn filter_manifests_by_voice<'a>(
    manifests: &'a [SophonManifestEntry],
    voice_langs: &[String],
) -> Vec<&'a SophonManifestEntry> {
    manifests
        .iter()
        .filter(|m| match matching_field_voice_lang(&m.matching_field) {
            Some(lang) => voice_langs.iter().any(|v| v.eq_ignore_ascii_case(lang)),
            None => true,
        })
        .collect()
}

/// 仅匹配基础包体 (`game`) 与用户选中的基础语音包（不包含可选章节/活动资源），
/// 适用于国服/国际服合并切换差分计算。
pub fn filter_base_manifests_by_voice<'a>(
    manifests: &'a [SophonManifestEntry],
    voice_langs: &[String],
) -> Vec<&'a SophonManifestEntry> {
    manifests
        .iter()
        .filter(|m| {
            let field = m.matching_field.to_ascii_lowercase();
            field == "game"
                || (KNOWN_VOICE_LANGS.contains(&field.as_str())
                    && voice_langs.iter().any(|v| v.eq_ignore_ascii_case(&field)))
        })
        .collect()
}
