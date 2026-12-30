use hoyo_core::api::{
    AssetChunk, AssetProperty, SophonDownloadInfo, SophonManifestEntry, SophonManifestMeta,
    SophonManifestProto, build_http_client, fetch_manifest_proto, filter_base_manifests_by_voice,
    filter_manifests_by_voice,
};
use hoyo_core::downloader::archive_engine::sanitize_archive_filename;
use hoyo_core::downloader::region_switch::{compute_switch_plan, switch_region_with_sources};
use hoyo_core::downloader::sophon_engine::{
    AssetSource, apply_predownload, filter_blacklisted_sources, predownload_with_sources,
    prune_removed_assets, sync_assets_streaming,
};
use hoyo_core::downloader::{DownloadBlacklist, DownloadControl, TaskPhase, md5_hex};
use hoyo_core::{Region, read_merged_active_region};
use hoyo_games::{GenshinModule, StarRailModule};
use prost::Message;
use std::collections::{HashMap, HashSet};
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
    let target = StarRailModule::hyp_target(Region::Cn);
    let applied = apply_predownload(
        &client,
        &target,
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
    let spec = GenshinModule::switch_spec();
    let first = switch_region_with_sources(
        &client,
        &spec,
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
        read_merged_active_region(&games_dir, &spec.dir_name),
        Some(Region::Global)
    );

    // 再次切回 CN：应直接从 .region_cache 恢复，下载数为 0
    let second = switch_region_with_sources(
        &client,
        &spec,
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

#[tokio::test]
async fn verify_and_repair_reuses_valid_large_chunk_and_repairs_corrupted_chunk() {
    use std::sync::Mutex;

    let chunk_size = 100 * 1024;
    let chunk1_data: Vec<u8> = (0..chunk_size).map(|i| (i % 251) as u8).collect();
    let chunk2_data: Vec<u8> = (0..chunk_size).map(|i| ((i * 7 + 13) % 251) as u8).collect();
    let mut expected = Vec::with_capacity(chunk1_data.len() + chunk2_data.len());
    expected.extend_from_slice(&chunk1_data);
    expected.extend_from_slice(&chunk2_data);

    let comp1 = zstd::stream::encode_all(chunk1_data.as_slice(), 1).unwrap();
    let comp2 = zstd::stream::encode_all(chunk2_data.as_slice(), 1).unwrap();

    let asset = AssetProperty {
        asset_name: "data/large.blk".into(),
        asset_chunks: vec![
            AssetChunk {
                chunk_name: "chk_large_1".into(),
                chunk_decompressed_hash_md5: md5_hex(&chunk1_data),
                chunk_on_file_offset: 0,
                chunk_size: comp1.len() as i64,
                chunk_size_decompressed: chunk1_data.len() as i64,
                chunk_decompressed_hash_xxh64: 0,
                chunk_hash_md5: md5_hex(&comp1),
            },
            AssetChunk {
                chunk_name: "chk_large_2".into(),
                chunk_decompressed_hash_md5: md5_hex(&chunk2_data),
                chunk_on_file_offset: chunk1_data.len() as i64,
                chunk_size: comp2.len() as i64,
                chunk_size_decompressed: chunk2_data.len() as i64,
                chunk_decompressed_hash_xxh64: 0,
                chunk_hash_md5: md5_hex(&comp2),
            },
        ],
        asset_type: 0,
        asset_size: expected.len() as i64,
        asset_hash_md5: md5_hex(&expected),
    };

    let mut store = HashMap::new();
    store.insert("chk_large_1".to_string(), comp1);
    store.insert("chk_large_2".to_string(), comp2);

    let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    let hits_srv = Arc::clone(&hits);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let store = store.clone();
            let hits = Arc::clone(&hits_srv);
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
                let key = path.trim_start_matches('/').to_string();
                *hits.lock().unwrap().entry(key.clone()).or_insert(0) += 1;
                if let Some(body) = store.get(&key) {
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

    let tmp = tempdir().unwrap();
    let game_dir = tmp.path().join("game");
    let state_dir = tmp.path().join("state");
    let file_path = game_dir.join("data/large.blk");
    std::fs::create_dir_all(file_path.parent().unwrap()).unwrap();

    // 写入损坏了第 2 个 chunk 的文件（长度与预期一致）。
    let mut corrupted = expected.clone();
    corrupted[chunk_size + 10] ^= 0xFF;
    corrupted[chunk_size + 500] ^= 0x55;
    std::fs::write(&file_path, &corrupted).unwrap();

    let sources = vec![AssetSource {
        url_prefix: format!("http://{addr}"),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![asset],
    }];
    let client = build_http_client().unwrap();
    let control = Arc::new(DownloadControl::new());

    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "test_large_repair",
        "1.0.0",
        &sources,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    let hit_map = hits.lock().unwrap();
    assert_eq!(hit_map.get("chk_large_1").copied().unwrap_or(0), 0);
    assert_eq!(hit_map.get("chk_large_2").copied().unwrap_or(0), 1);
    assert_eq!(std::fs::read(&file_path).unwrap(), expected);
}

#[test]
fn download_blacklist_filters_deleted_assets_and_normalizes_paths() {
    let blacklist = DownloadBlacklist::parse(
        "\u{feff}{\"fileName\":\"StarRail_Data\\\\Persistent\\\\Audio\\\\old.pck\"}\n\nnot-json\n{\"fileName\":\"./video/old.usm\"}\n",
    );
    assert!(!blacklist.is_empty());
    assert!(blacklist.contains("StarRail_Data/Persistent/Audio/old.pck"));
    assert!(blacklist.contains("video\\old.usm"));

    let sources = vec![AssetSource {
        url_prefix: "http://example.com".into(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![
            AssetProperty {
                asset_name: "StarRail_Data/Persistent/Audio/old.pck".into(),
                asset_chunks: Vec::new(),
                asset_type: 0,
                asset_size: 10,
                asset_hash_md5: "a".into(),
            },
            AssetProperty {
                asset_name: "StarRail_Data/Persistent/Audio/keep.pck".into(),
                asset_chunks: Vec::new(),
                asset_type: 0,
                asset_size: 20,
                asset_hash_md5: "b".into(),
            },
        ],
    }];
    let filtered = filter_blacklisted_sources(&sources, &blacklist);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].assets.len(), 1);
    assert_eq!(
        filtered[0].assets[0].asset_name,
        "StarRail_Data/Persistent/Audio/keep.pck"
    );
}

#[tokio::test]
async fn starrail_switch_repairs_missing_shared_file_and_respects_blacklist() {
    let mut store = HashMap::new();
    let common_present = make_asset(
        "StarRail_Data/common_present.bin",
        b"common-present",
        "chk_common_present",
        &mut store,
    );
    let common_missing = make_asset(
        "StarRail_Data/common_missing.bin",
        b"common-missing",
        "chk_common_missing",
        &mut store,
    );
    let old_deleted = make_asset(
        "StarRail_Data/old_deleted.bin",
        b"old-deleted",
        "chk_old_deleted",
        &mut store,
    );
    let cn_bin = make_asset(
        "StarRail.exe",
        b"cn-binary",
        "chk_cn_bin",
        &mut store,
    );
    let gl_bin = make_asset(
        "StarRail.exe",
        b"global-binary",
        "chk_gl_bin",
        &mut store,
    );

    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let games_dir = tmp.path().join("games");
    let game_dir = games_dir.join("StarRail");
    let state_dir = tmp.path().join("state");
    let control = Arc::new(DownloadControl::new());

    let cn_src = vec![AssetSource {
        url_prefix: base_url.clone(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![
            common_present.clone(),
            common_missing.clone(),
            old_deleted.clone(),
            cn_bin,
        ],
    }];
    let gl_src = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![common_present, common_missing, old_deleted, gl_bin],
    }];

    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "starrail",
        "4.8.0",
        &cn_src,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    // 模拟用户删除了旧资源，并且一个双端相同的公共文件本地缺失。
    std::fs::remove_file(game_dir.join("StarRail_Data/common_missing.bin")).unwrap();
    std::fs::remove_file(game_dir.join("StarRail_Data/old_deleted.bin")).unwrap();
    let blacklist_path = game_dir.join("StarRail_Data/Persistent/DownloadBlacklist.json");
    std::fs::create_dir_all(blacklist_path.parent().unwrap()).unwrap();
    std::fs::write(
        &blacklist_path,
        "{\"fileName\":\"StarRail_Data\\\\old_deleted.bin\"}\n",
    )
    .unwrap();

    let spec = StarRailModule::switch_spec();
    let plan = compute_switch_plan(
        &spec,
        Region::Cn,
        Region::Global,
        "4.8.0",
        &games_dir,
        &game_dir,
        &cn_src,
        &gl_src,
    )
    .unwrap();
    assert_eq!(plan.to_download_files, 2);
    assert!(
        plan.sample_downloads
            .iter()
            .any(|name| name == "StarRail_Data/common_missing.bin")
    );
    assert!(
        !plan
            .sample_downloads
            .iter()
            .any(|name| name == "StarRail_Data/old_deleted.bin")
    );

    let summary = switch_region_with_sources(
        &client,
        &spec,
        Region::Cn,
        Region::Global,
        "4.8.0",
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
    assert_eq!(summary.downloaded_files, 2);
    assert!(game_dir.join("StarRail_Data/common_present.bin").is_file());
    assert_eq!(
        std::fs::read(game_dir.join("StarRail_Data/common_missing.bin")).unwrap(),
        b"common-missing"
    );
    assert!(!game_dir.join("StarRail_Data/old_deleted.bin").exists());
    assert_eq!(std::fs::read(game_dir.join("StarRail.exe")).unwrap(), b"global-binary");
}

#[test]
fn prune_removed_assets_only_deletes_previous_managed_files() {
    let tmp = tempdir().unwrap();
    let game_dir = tmp.path().join("game");
    std::fs::create_dir_all(game_dir.join("data")).unwrap();
    std::fs::write(game_dir.join("data/obsolete.bin"), b"old").unwrap();
    std::fs::write(game_dir.join("data/kept.bin"), b"new").unwrap();
    std::fs::write(game_dir.join("user-file.txt"), b"user").unwrap();

    let previous = vec![
        "data/obsolete.bin".to_string(),
        "data/kept.bin".to_string(),
        "../outside.txt".to_string(),
    ];
    let current = HashSet::from(["data/kept.bin".to_string()]);
    let removed = prune_removed_assets(&game_dir, &previous, &current);
    assert_eq!(removed, 1);
    assert!(!game_dir.join("data/obsolete.bin").exists());
    assert!(game_dir.join("data/kept.bin").is_file());
    assert!(game_dir.join("user-file.txt").is_file());
}

#[test]
fn sanitize_archive_filename_blocks_traversal() {
    assert_eq!(
        sanitize_archive_filename("Beyond_Release.zip.001").unwrap(),
        "Beyond_Release.zip.001"
    );
    for bad in ["", ".", "..", "../evil.zip", "dir/evil.zip", "dir\\evil.zip", "a..b.zip"] {
        assert!(sanitize_archive_filename(bad).is_err(), "应拒绝非法文件名: {bad}");
    }
}

#[tokio::test]
async fn switch_region_rolls_back_on_cancel_during_diff() {
    let mut store = HashMap::new();
    let shared_cn = make_asset(
        "YuanShen_Data/common.blk",
        b"identical",
        "chk_rb_common",
        &mut store,
    );
    let shared_gl = AssetProperty {
        asset_name: "GenshinImpact_Data/common.blk".into(),
        ..shared_cn.clone()
    };
    let cn_exe = make_asset("YuanShen.exe", b"cn-exe", "chk_rb_cn", &mut store);
    let gl_exe = make_asset("GenshinImpact.exe", b"gl-exe", "chk_rb_gl", &mut store);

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

    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "genshin_rb",
        "7.4.0",
        &cn_src,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    // 在 Step 3 差异检查开始时触发取消，验证已暂存文件和重命名的数据目录完整回滚。
    let spec = GenshinModule::switch_spec();
    let cancel_ctrl = Arc::clone(&control);
    let res = switch_region_with_sources(
        &client,
        &spec,
        Region::Cn,
        Region::Global,
        "7.4.0",
        &games_dir,
        &game_dir,
        &state_dir,
        &cn_src,
        &gl_src,
        2,
        &control,
        &mut |p| {
            if p.phase == TaskPhase::SwitchingRegion && p.total_items > 0 {
                cancel_ctrl.cancel();
            }
        },
    )
    .await;

    assert!(matches!(res, Err(hoyo_core::CoreError::Cancelled)));
    assert!(game_dir.join("YuanShen.exe").is_file());
    assert!(game_dir.join("YuanShen_Data/common.blk").is_file());
    assert!(!game_dir.join("GenshinImpact_Data").exists());
}

#[tokio::test]
async fn switch_region_refreshes_cached_config_ini_version() {
    let mut store = HashMap::new();
    let cn_exe = make_asset("YuanShen.exe", b"cn-740", "chk_v_cn", &mut store);
    let gl_exe = make_asset("GenshinImpact.exe", b"gl-740", "chk_v_gl", &mut store);

    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let games_dir = tmp.path().join("games");
    let game_dir = games_dir.join("GenshinImpact");
    let state_dir = tmp.path().join("state");
    let control = Arc::new(DownloadControl::new());

    let cn_src = vec![AssetSource {
        url_prefix: base_url.clone(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![cn_exe],
    }];
    let gl_src = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![gl_exe],
    }];

    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        "genshin_ini",
        "7.4.0",
        &cn_src,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    // 预置旧版国际服 config.ini 缓存（含额外字段）。
    let cache_gl = games_dir
        .join(".region_cache")
        .join("GenshinImpact")
        .join("global");
    std::fs::create_dir_all(&cache_gl).unwrap();
    std::fs::write(
        cache_gl.join("config.ini"),
        "[General]\nchannel=1\ncps=hoyoverse\nsub_channel=0\ngame_version=7.3.0\ncustom_note=keep_me\n",
    )
    .unwrap();

    let spec = GenshinModule::switch_spec();
    switch_region_with_sources(
        &client,
        &spec,
        Region::Cn,
        Region::Global,
        "7.4.0",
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

    let ini = hoyo_core::GameConfigIni::read(&game_dir).unwrap();
    assert_eq!(ini.game_version.as_deref(), Some("7.4.0"));
    assert_eq!(ini.guess_region(), Some(Region::Global));
    assert!(ini.format().contains("custom_note=keep_me"));
}

#[tokio::test]
async fn apply_predownload_honors_blacklist_and_prunes_stale_assets() {
    let mut store = HashMap::new();
    let v1_keep = make_asset("data/keep.blk", b"keep-v1", "chk_ap_k1", &mut store);
    let v1_old = make_asset("data/old.blk", b"old-v1", "chk_ap_old", &mut store);
    let v2_keep = make_asset("data/keep.blk", b"keep-v2", "chk_ap_k2", &mut store);
    let v2_blacklisted = make_asset(
        "data/deleted_audio.pck",
        b"should-not-restore",
        "chk_ap_bl",
        &mut store,
    );

    let base_url = start_chunk_server(store).await;
    let client = build_http_client().unwrap();
    let tmp = tempdir().unwrap();
    let game_dir = tmp.path().join("game");
    let state_dir = tmp.path().join("state");
    let control = Arc::new(DownloadControl::new());
    let target = StarRailModule::hyp_target(Region::Cn);

    let src_v1 = vec![AssetSource {
        url_prefix: base_url.clone(),
        url_suffix: String::new(),
        compressed: true,
        assets: vec![v1_keep, v1_old],
    }];

    // 手动写入 v1 受管清单并落盘 v1 文件，模拟此前由启动器安装。
    sync_assets_streaming(
        &client,
        &game_dir,
        &state_dir,
        &target.biz,
        "1.0.0",
        &src_v1,
        None,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::write(
        state_dir.join(format!("{}.assets.json", target.biz)),
        serde_json::json!({ "assets": ["data/keep.blk", "data/old.blk"] }).to_string(),
    )
    .unwrap();

    // 写入黑名单，标记 deleted_audio.pck 无需下载。
    let bl_path = target.download_blacklist_path(&game_dir).unwrap();
    std::fs::create_dir_all(bl_path.parent().unwrap()).unwrap();
    std::fs::write(&bl_path, "{\"fileName\":\"data\\\\deleted_audio.pck\"}\n").unwrap();

    let src_v2 = vec![AssetSource {
        url_prefix: base_url,
        url_suffix: String::new(),
        compressed: true,
        assets: vec![v2_keep, v2_blacklisted],
    }];
    predownload_with_sources(
        &client,
        &game_dir,
        "2.0.0",
        &src_v2,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    apply_predownload(
        &client,
        &target,
        &game_dir,
        &state_dir,
        2,
        &control,
        &mut |_| {},
    )
    .await
    .unwrap();

    assert_eq!(std::fs::read(game_dir.join("data/keep.blk")).unwrap(), b"keep-v2");
    assert!(!game_dir.join("data/old.blk").exists());
    assert!(!game_dir.join("data/deleted_audio.pck").exists());
    assert!(!game_dir.join(".predownload").exists());
}
