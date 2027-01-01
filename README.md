# HoYo Launcher

面向 Linux 的原生 miHoYo 游戏聚合启动器，使用 Rust + GTK4 / libadwaita 编写，基于 `dwproton` + `umu-launcher` 方案运行。

## 主要特性

- **统一运行时管理**：默认共用系统 `dwproton`，未安装时自动按 `系统 dwproton → 系统其他 Proton → 启动器受管 dwproton → 自动下载` 顺序解析；暂不直接调用原生 Wine。
- **模块化游戏支持（4 层架构）**：
  1. **主动适配**：项目本身维护原神、崩坏：星穹铁道、绝区零（双服合并切换、Sophon 流式下载、预下载、绝区零 DX12）。
  2. **米哈游官方自动解析**：自动同步官方 HYP 目录（崩坏3、星布谷地、崩坏：因缘精灵及未来新作），未专精游戏直通 `dwproton + umu-run`（无额外专用配置），资源全走官方途径。
  3. **第三方厂商适配**：内置明日方舟：终末地（鹰角网络 / Gryphline 官方接口 + 分卷归档下载）。
  4. **用户手动配置**：支持 TOML 配置文件（`games.d/*.toml`）、外部可执行插件协议（`plugins/*`）及 `hoyo-core::GameModule` Rust crate 扩展。
- **自定义主页游戏列表**：默认仅展示核心三作与用户自定义游戏，可在侧边栏底部「管理游戏库」中自由勾选与排序，并内置鸣潮、异环、白银之城与通用 TOML 模板。
- **边下载边解压与预下载**：基于 Sophon 分块清单，下载 zstd 压缩块后在内存解压并校验 MD5，直接按偏移写入目标文件；支持暂停/继续/取消、断点续传、预下载与应用预下载。若分支无 Sophon 清单则回退到 `getGamePackages` 归档安装。
- **国服 / 国际服合并储存与一键切换**：原神、星穹铁道、绝区零支持通过同级 `.region_cache` 目录实现差分切换（原神自动原子重命名 `YuanShen_Data` ↔ `GenshinImpact_Data`）；崩坏3因双端版本长期不同步，强制保持独立目录。
- **绝区零 DX12 与原神帧率解锁**：绝区零内置 `-use-d3d12` 开关；原神（国服 / 国际服）内置基于开源 `mkrsym1/fpsunlock` 的帧率上限解锁（按需自动下载至受管工具目录，支持自定义路径与一键更新）。
- **显卡与 GameMode**：双显卡自动注入 NVIDIA PRIME / `DRI_PRIME` 独显卸载变量；检测到 `gamemoderun` 时默认启用 GameMode。
- **启动自定义与常用预设**：支持全局默认与按游戏的附加参数、环境变量、启动包装命令（如 Gamescope）和工作目录覆盖，并提供 MangoHud、DXVK HUD、Proton 日志、Wayland、兼容排障等可合并预设。
- **电源与窗口行为**：下载期间默认阻止系统睡眠（暂停或完成后自动恢复）；支持启动游戏时自动关闭启动器，并可选择退出游戏后重新打开或直接退出。
- **原生桌面 UI**：严格遵循 GNOME HIG / Adwaita 规范，无 WebView / Tauri 依赖。

## 依赖

运行依赖：
- `umu-launcher`（`umu-run`）
- `gtk4`、`libadwaita`
- 可选：`dwproton`（推荐，未安装时启动器会自动从 `dawn-winery/dwproton-mirror` 下载）
- 可选：`gamemode`（`gamemoderun`）、`7z`（仅归档回退下载需要）

构建依赖：
- Rust（1.85+，推荐最新稳定版）
- `pkg-config`、`gtk4`、`libadwaita-1`、`zstd`、`openssl` 开发头文件

## 构建与运行

```bash
# 编译发布版
cargo build --release

# 启动图形界面
./target/release/hoyo-launcher

# 命令行环境与模块诊断
./target/release/hoyo-launcher --print-env
./target/release/hoyo-launcher --list-games
./target/release/hoyo-launcher --check-api

# 运行独立测试套件
cargo test --workspace
```

桌面快捷方式模板位于 [assets/hoyo-launcher.desktop](assets/hoyo-launcher.desktop)，图标位于 [assets/icons/hoyo-launcher.svg](assets/icons/hoyo-launcher.svg)。

## 打包与安装

项目提供统一的 [nfpm.yaml](packaging/nfpm.yaml) 与 [scripts/package.sh](scripts/package.sh)，一键生成 `.deb`、`.rpm` 与 Arch Linux `.pkg.tar.zst` 安装包：

```bash
# 本地一键编译并打包全部格式（输出至 dist/，同时生成 SHA256SUMS）
./scripts/package.sh

# 仅打包指定格式或复用已编译好的 target/release/hoyo-launcher
./scripts/package.sh --skip-build deb rpm arch
```

- **Arch Linux**：`sudo pacman -U dist/hoyo-launcher-*.pkg.tar.zst`（也提供原生 [PKGBUILD](packaging/arch/PKGBUILD)，可在 `packaging/arch/` 下执行 `makepkg -si`）
- **Debian / Ubuntu**：`sudo apt install ./dist/hoyo-launcher_*.deb`
- **Fedora / RHEL**：`sudo dnf install ./dist/hoyo-launcher-*.rpm`

推送 `v*` 标签到 GitHub 时，[.github/workflows/release.yml](.github/workflows/release.yml) 会在 Ubuntu 24.04、Fedora 与 Arch Linux 容器中分别原生编译并自动发布 3 种安装包与 `SHA256SUMS`。

> **提示**：跨发行版分发时建议使用对应发行版原生编译的包（CI 已自动处理），避免不同发行版间 `glibc`、`OpenSSL`（如 Arch 的 `libssl.so.4` vs Ubuntu/Fedora 的 `libssl.so.3`）版本不一致。

## 更多文档

- [架构设计与两项合并评估](docs/architecture.md)
- [游戏模块体系与自定义/插件扩展指南](docs/game-modules.md)
- [日常使用指南](docs/usage.md)
- [更新日志](CHANGELOG.md)
