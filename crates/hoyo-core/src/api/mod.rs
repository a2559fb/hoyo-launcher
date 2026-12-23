pub mod hyp;
pub mod sophon;

pub use reqwest::Client as HttpClient;

pub use hyp::{
    BasicGameInfo, BranchCategory, BranchDetail, GameBranch, GameLaunchConfig, GamePackageEntry,
    GamePackageSet, HypClient, HypGame, HypGameDisplay, HypRegionCatalog, PackageFile,
    build_http_client, de_u64_lenient, get_json_with_retry,
};
pub use sophon::{
    AssetChunk, AssetProperty, SophonBuild, SophonDownloadInfo, SophonManifestEntry,
    SophonManifestMeta, SophonManifestProto, SophonStats, fetch_build, fetch_manifest_proto,
    filter_base_manifests_by_voice, filter_manifests_by_voice, join_url,
};
