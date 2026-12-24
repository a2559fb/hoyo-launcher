use std::path::PathBuf;

/// XDG 目录与默认启动器路径集合。
#[derive(Debug, Clone)]
pub struct LauncherPaths {
    pub config_file: PathBuf,
    pub games_config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub runners_dir: PathBuf,
    pub tools_dir: PathBuf,
    pub plugins_dir: PathBuf,
    pub state_dir: PathBuf,
    pub hyp_catalog_cache_file: PathBuf,
    pub cache_dir: PathBuf,
    pub image_cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub default_games_dir: PathBuf,
    pub default_prefixes_dir: PathBuf,
}

impl LauncherPaths {
    pub const APP_DIR: &'static str = "hoyo-launcher";

    pub fn resolve() -> Self {
        let config_base = dirs::config_dir().unwrap_or_else(|| PathBuf::from(".config"));
        let data_base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".local/share"));
        let cache_base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".cache"));
        let state_base = dirs::state_dir().unwrap_or_else(|| data_base.clone());
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));

        let config_dir = config_base.join(Self::APP_DIR);
        let data_dir = data_base.join(Self::APP_DIR);
        let state_dir = data_dir.join("state");
        let cache_dir = cache_base.join(Self::APP_DIR);
        let games_root = home.join("Games").join("HoYoLauncher");

        Self {
            config_file: config_dir.join("config.toml"),
            games_config_dir: config_dir.join("games.d"),
            runners_dir: data_dir.join("runners"),
            tools_dir: data_dir.join("tools"),
            plugins_dir: data_dir.join("plugins"),
            hyp_catalog_cache_file: state_dir.join("hyp_catalog_cache.json"),
            state_dir,
            image_cache_dir: cache_dir.join("images"),
            logs_dir: state_base.join(Self::APP_DIR).join("logs"),
            default_games_dir: games_root.join("games"),
            default_prefixes_dir: games_root.join("prefixes"),
            data_dir,
            cache_dir,
        }
    }

    /// 供测试或便携模式使用的隔离路径。
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        let state_dir = data_dir.join("state");
        let cache_dir = root.join("cache");
        Self {
            config_file: config_dir.join("config.toml"),
            games_config_dir: config_dir.join("games.d"),
            runners_dir: data_dir.join("runners"),
            tools_dir: data_dir.join("tools"),
            plugins_dir: data_dir.join("plugins"),
            hyp_catalog_cache_file: state_dir.join("hyp_catalog_cache.json"),
            state_dir,
            image_cache_dir: cache_dir.join("images"),
            logs_dir: root.join("state").join("logs"),
            default_games_dir: root.join("games"),
            default_prefixes_dir: root.join("prefixes"),
            data_dir,
            cache_dir,
        }
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        if let Some(parent) = self.config_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::create_dir_all(&self.games_config_dir)?;
        std::fs::create_dir_all(&self.runners_dir)?;
        std::fs::create_dir_all(&self.tools_dir)?;
        std::fs::create_dir_all(&self.plugins_dir)?;
        std::fs::create_dir_all(&self.state_dir)?;
        std::fs::create_dir_all(&self.image_cache_dir)?;
        std::fs::create_dir_all(&self.logs_dir)?;
        Ok(())
    }
}
