pub mod hyp;
pub mod sophon;

pub use reqwest::Client as HttpClient;

pub use hyp::{
    BasicGameInfo, BranchDetail, GameBranch, GameLaunchConfig, GamePackageEntry, GamePackageSet,
    HypClient, HypGame, PackageFile, RegionSnapshot, build_http_client,
};
pub use sophon::{
    AssetChunk, AssetProperty, SophonBuild, SophonDownloadInfo, SophonManifestEntry,
    SophonManifestMeta, SophonManifestProto, SophonStats, fetch_build, fetch_manifest_proto,
    filter_base_manifests_by_voice, filter_manifests_by_voice, join_url,
};
