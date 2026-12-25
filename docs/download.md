---
aside: false
---

# 下载

<DownloadPanel />

## 校验

下载对应安装包与 `SHA256SUMS` 后执行：

```bash
sha256sum -c --ignore-missing SHA256SUMS
```

建议使用与当前发行版匹配的原生编译包，避免 `glibc` 或 `OpenSSL` 版本不一致（如 Arch 的 `libssl.so.4` 与 Ubuntu/Fedora 的 `libssl.so.3`）。

## 依赖

| 发行版 | 必需依赖 | 推荐 / 可选依赖 |
| --- | --- | --- |
| Arch Linux | `gtk4`、`libadwaita`、`zstd`、`xz`、`openssl`、`umu-launcher` | `dwproton-bin`、`gamemode`、`7zip` |
| Debian / Ubuntu | `libgtk-4-1`、`libadwaita-1-0`、`libzstd1`、`liblzma5`、`libssl3t64 \| libssl3` | `gamemode`、`p7zip-full`、`umu-launcher` |
| Fedora / RHEL | `gtk4`、`libadwaita`、`libzstd`、`xz-libs`、`openssl-libs` | `umu-launcher`、`gamemode`、`p7zip` |

## 从源码构建

需要 Rust `1.85+` 及系统开发包。

::: code-group

```bash [Arch Linux]
sudo pacman -S --needed base-devel rust pkgconf gtk4 libadwaita zstd xz openssl
```

```bash [Debian / Ubuntu]
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config libssl-dev libzstd-dev liblzma-dev \
  libgtk-4-dev libadwaita-1-dev
```

```bash [Fedora]
sudo dnf install -y \
  gcc gcc-c++ make pkgconf-pkg-config openssl-devel libzstd-devel xz-devel \
  gtk4-devel libadwaita-devel
```

:::

```bash
git clone https://github.com/a2559fb/hoyo-launcher.git
cd hoyo-launcher
cargo build --release
./target/release/hoyo-launcher
```

Arch Linux 亦可直接通过 [`packaging/arch/PKGBUILD`](https://github.com/a2559fb/hoyo-launcher/blob/main/packaging/arch/PKGBUILD) 构建：

```bash
cd packaging/arch
makepkg -si
```
