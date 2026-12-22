use hoyo_core::api::{
    AssetChunk, AssetProperty, SophonDownloadInfo, SophonManifestEntry, SophonManifestMeta,
    SophonManifestProto, build_http_client, fetch_manifest_proto, filter_base_manifests_by_voice,
    filter_manifests_by_voice,
};
use hoyo_core::downloader::region_switch::switch_region_with_sources;
use hoyo_core::downloader::sophon_engine::{
    AssetSource, apply_predownload, predownload_with_sources, sync_assets_streaming,
};
use hoyo_core::downloader::{DownloadControl, TaskPhase, md5_hex};
use hoyo_core::{CoreError, GameId, GameKind, Region, read_merged_active_region};
use prost::Message;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn start_chunk_server(chunks: HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let chunks = chunks.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let key = path.trim_start_matches('/');
                if let Some(body) = chunks.get(key) {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                } else {
                    let _ = socket
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });
    format!("http://{addr}")
}

fn make_asset(
    name: &str,
    content: &[u8],
    chunk_name: &str,
    store: &mut HashMap<String, Vec<u8>>,
) -> AssetProperty {
    let compressed = zstd::stream::encode_all(content, 1).unwrap();
    let chunk = AssetChunk {
        chunk_name: chunk_name.to_string(),
        chunk_decompressed_hash_md5: md5_hex(content),
        chunk_on_file_offset: 0,
        chunk_size: compressed.len() as i64,
        chunk_size_decompressed: content.len() as i64,
        chunk_decompressed_hash_xxh64: 0,
        chunk_hash_md5: md5_hex(&compressed),
    };
    store.insert(chunk_name.to_string(), compressed);
    AssetProperty {
        asset_name: name.to_string(),
        asset_chunks: vec![chunk],
        asset_type: 0,
        asset_size: content.len() as i64,
        asset_hash_md5: md5_hex(content),
    }
}

#[tokio::test]
async fn streaming_download_predownload_and_apply_end_to_end() {
    let mut store = HashMap::new();
    let v1_asset = make_asset(
        "data/shared.blk",
        b"shared-payload-v1",
        "chk_v1_a",
        &mut store,
    );
    let v2_asset = make_asset(
        "data/shared.blk",
        b"shared-payload-v2-updated",
        "chk_v2_a",
        &mut store,
    );

    let proto_roundtrip = SophonManifestProto::decode(
        SophonManifestProto {
            assets: vec![v1_asset.clone()],
        }
        .encode_to_vec()
        .as_slice(),
    )
    .unwrap();
    assert_eq!(proto_roundtrip.assets[0].asset_name, "data/shared.blk");

    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let game_dir = tmp.path().join("game");
    let state_dir = tmp.path().join("state");
    let control = Arc::new(DownloadControl::new());

    let src_v1 = vec![AssetSource {
        url_prefix: base_url.clone(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![v1_asset],
    }];

    // 边下载边解压写入
    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "test_game",
        "1.0.0",
        &src_v1,
        None,
        4,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(game_dir.join("data/shared.blk")).unwrap(),
        b"shared-payload-v1"
    );

    // 预下载 2.0.0，原文件必须保持 1.0.0 不变
    let src_v2 = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![v2_asset],
    }];
    let meta = predownload_with_sources(
        &client,
        &game_dir,
        "2.0.0",
        &src_v2,
        4,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(meta.tag, "2.0.0");
    assert_eq!(
        std::fs::read(game_dir.join("data/shared.blk")).unwrap(),
        b"shared-payload-v1"
    );

    // 应用预下载更新到 2.0.0
    let applied = apply_predownload(
        &client,
        GameId::new(GameKind::StarRail, Region::Cn),
        &game_dir,
        &state_dir,
        4,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(applied, "2.0.0");
    assert_eq!(
        std::fs::read(game_dir.join("data/shared.blk")).unwrap(),
        b"shared-payload-v2-updated"
    );
}

#[tokio::test]
async fn genshin_region_switch_renames_data_dir_and_caches_diff() {
    let mut store = HashMap::new();
    let shared_cn = make_asset(
        "YuanShen_Data/StreamingAssets/common.blk",
        b"identical-blk",
        "chk_common",
        &mut store,
    );
    let shared_gl = AssetProperty {
        asset_name: "GenshinImpact_Data/StreamingAssets/common.blk".into(),
        ..shared_cn.clone()
    };
    let cn_exe = make_asset("YuanShen.exe", b"cn-exe-bytes", "chk_cn_exe", &mut store);
    let gl_exe = make_asset(
        "GenshinImpact.exe",
        b"global-exe-bytes",
        "chk_gl_exe",
        &mut store,
    );

    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let games_dir = tmp.path().join("games");
    let game_dir = games_dir.join("genshin");
    let state_dir = tmp.path().join("state");
    let control = Arc::new(DownloadControl::new());

    let cn_src = vec![AssetSource {
        url_prefix: base_url.clone(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![shared_cn, cn_exe],
    }];
    let gl_src = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![shared_gl, gl_exe],
    }];

    // 先安装国服
    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "genshin",
        "7.3.0",
        &cn_src,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    // 首次切换：CN -> Global（下载 global exe，原子重命名 YuanShen_Data -> GenshinImpact_Data）
    let first = switch_region_with_sources(
        &client,
        GameKind::Genshin,
        Region::Cn,
        Region::Global,
        "7.3.0",
        &games_dir,
        &game_dir,
        &state_dir,
        &cn_src,
        &gl_src,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(first.stashed_files, 1);
    assert_eq!(first.downloaded_files, 1);
    assert!(game_dir.join("GenshinImpact.exe").is_file());
    assert!(
        game_dir
            .join("GenshinImpact_Data/StreamingAssets/common.blk")
            .is_file()
    );
    assert!(!game_dir.join("YuanShen.exe").exists());
    assert_eq!(
        read_merged_active_region(&games_dir, GameKind::Genshin),
        Some(Region::Global)
    );

    // 再次切回 CN：应直接从 .region_cache 恢复，下载数为 0
    let second = switch_region_with_sources(
        &client,
        GameKind::Genshin,
        Region::Global,
        Region::Cn,
        "7.3.0",
        &games_dir,
        &game_dir,
        &state_dir,
        &gl_src,
        &cn_src,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(second.restored_from_cache, 1);
    assert_eq!(second.downloaded_files, 0);
    assert!(game_dir.join("YuanShen.exe").is_file());
    assert!(
        game_dir
            .join("YuanShen_Data/StreamingAssets/common.blk")
            .is_file()
    );

    // 崩坏3必须拒绝切换
    let err = switch_region_with_sources(
        &client,
        GameKind::Honkai3,
        Region::Cn,
        Region::Global,
        "9.2.0",
        &games_dir,
        &game_dir,
        &state_dir,
        &[],
        &[],
        1,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::RegionSwitchUnsupported(_)));
}

#[test]
fn voice_filter_handles_prefixed_chapter_manifests() {
    fn entry(field: &str) -> SophonManifestEntry {
        SophonManifestEntry {
            category_id: "1".into(),
            category_name: field.into(),
            matching_field: field.into(),
            manifest: SophonManifestMeta {
                id: "m".into(),
                checksum: String::new(),
                compressed_size: 0,
                uncompressed_size: 0,
            },
            chunk_download: SophonDownloadInfo {
                encryption: 0,
                password: String::new(),
                compression: 1,
                url_prefix: "http://example.com".into(),
                url_suffix: String::new(),
            },
            manifest_download: SophonDownloadInfo {
                encryption: 0,
                password: String::new(),
                compression: 1,
                url_prefix: "http://example.com".into(),
                url_suffix: String::new(),
            },
            stats: None,
        }
    }

    let entries = vec![
        entry("game"),
        entry("zh-cn"),
        entry("ja-jp"),
        entry("ja-jp-10111"),
        entry("zh-cn-10111"),
        entry("10108"),
    ];
    let voices = vec!["zh-cn".to_string()];

    let filtered: Vec<&str> = filter_manifests_by_voice(&entries, &voices)
        .into_iter()
        .map(|e| e.matching_field.as_str())
        .collect();
    assert_eq!(filtered, vec!["game", "zh-cn", "zh-cn-10111", "10108"]);

    let base_only: Vec<&str> = filter_base_manifests_by_voice(&entries, &voices)
        .into_iter()
        .map(|e| e.matching_field.as_str())
        .collect();
    assert_eq!(base_only, vec!["game", "zh-cn"]);
}

#[tokio::test]
async fn fetch_manifest_retries_on_503_and_truncated_body() {
    let raw_proto = SophonManifestProto {
        assets: vec![AssetProperty {
            asset_name: "ok.bin".into(),
            asset_chunks: vec![],
            asset_type: 0,
            asset_size: 0,
            asset_hash_md5: String::new(),
        }],
    }
    .encode_to_vec();
    let compressed = zstd::stream::encode_all(raw_proto.as_slice(), 1).unwrap();
    let expected_len = compressed.len() as u64;

    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempts);
    let body_srv = compressed.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let attempts_conn = Arc::clone(&attempts_srv);
            let body = body_srv.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let n = attempts_conn.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    let _ = socket
                        .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else if n == 1 {
                    let partial = &body[..body.len().saturating_sub(2).max(1)];
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        partial.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(partial).await;
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                }
            });
        }
    });

    let entry = SophonManifestEntry {
        category_id: "1".into(),
        category_name: "game".into(),
        matching_field: "game".into(),
        manifest: SophonManifestMeta {
            id: "manifest_test".into(),
            checksum: String::new(),
            compressed_size: expected_len,
            uncompressed_size: raw_proto.len() as u64,
        },
        chunk_download: SophonDownloadInfo {
            encryption: 0,
            password: String::new(),
            compression: 1,
            url_prefix: format!("http://{addr}"),
            url_suffix: String::new(),
        },
        manifest_download: SophonDownloadInfo {
            encryption: 0,
            password: String::new(),
            compression: 1,
            url_prefix: format!("http://{addr}"),
            url_suffix: String::new(),
        },
        stats: None,
    };

    let client = build_http_client().unwrap();
    let proto = fetch_manifest_proto(&client, &entry).await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(proto.assets.len(), 1);
    assert_eq!(proto.assets[0].asset_name, "ok.bin");
}

#[tokio::test]
async fn predownload_reports_verifying_progress_and_preserves_existing_files() {
    let mut store = HashMap::new();
    let asset = make_asset(
        "data/live.blk",
        b"new-version-bytes",
        "chk_new_live",
        &mut store,
    );
    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let game_dir = tmp.path().join("game");
    std::fs::create_dir_all(game_dir.join("data")).unwrap();
    std::fs::write(game_dir.join("data/live.blk"), b"current-live-bytes").unwrap();

    let sources = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![asset],
    }];
    let control = Arc::new(DownloadControl::new());
    let mut phases = Vec::new();
    let meta = predownload_with_sources(
        &client,
        &game_dir,
        "4.8.0",
        &sources,
        2,
        &control,
        &mut |p| phases.push(p.phase),
    )
    .await
    .unwrap();

    assert_eq!(meta.tag, "4.8.0");
    assert!(phases.contains(&TaskPhase::Verifying));
    assert_eq!(
        std::fs::read(game_dir.join("data/live.blk")).unwrap(),
        b"current-live-bytes"
    );
}
