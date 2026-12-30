#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

SKIP_BUILD=0
OFFLINE=0
VERSION=""
RELEASE="1"
PKG_ARCH=""
OUT_DIR="dist"
TARGETS=()

usage() {
    cat <<'EOF'
用法: ./scripts/package.sh [选项] [目标...]

目标（可多选，留空表示全部打包）:
  deb       生成 Debian/Ubuntu (.deb) 安装包
  rpm       生成 Fedora/RHEL/openSUSE (.rpm) 安装包
  arch      生成 Arch Linux (.pkg.tar.zst) 安装包

选项:
  --skip-build        跳过 cargo build --release，直接使用已有二进制
  --offline           传递给 cargo build 的 --offline 参数
  --version <ver>     覆盖版本号（默认从 Cargo.toml 读取）
  --release <rel>     覆盖发布号（默认 1）
  --arch <arch>       目标架构：amd64 / arm64（默认按本机 uname -m 检测）
  --out <dir>         输出目录（默认 dist）
  -h, --help          显示此帮助
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        deb|rpm|arch)
            TARGETS+=("$1")
            shift
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        --offline)
            OFFLINE=1
            shift
            ;;
        --version)
            VERSION="${2:?--version 需要参数}"
            shift 2
            ;;
        --release)
            RELEASE="${2:?--release 需要参数}"
            shift 2
            ;;
        --arch)
            PKG_ARCH="${2:?--arch 需要参数}"
            shift 2
            ;;
        --out)
            OUT_DIR="${2:?--out 需要参数}"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "错误: 未知参数 '$1'" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ ${#TARGETS[@]} -eq 0 ]]; then
    TARGETS=(deb rpm arch)
fi

if ! command -v nfpm >/dev/null 2>&1; then
    echo "错误: 未找到 nfpm。请先安装 nfpm：" >&2
    echo "  Arch Linux: sudo pacman -S nfpm" >&2
    echo "  其他发行版: https://nfpm.goreleaser.com/install/" >&2
    exit 1
fi

if [[ -z "$VERSION" ]]; then
    VERSION="$(awk '
        /^\[workspace\.package\]/ { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=/ {
            sub(/^[^=]*=[[:space:]]*/, "")
            gsub(/[[:space:]"]/, "")
            print
            exit
        }
    ' Cargo.toml)"
fi
VERSION="${VERSION#v}"
if [[ -z "$VERSION" ]]; then
    echo "错误: 无法从 Cargo.toml 读取版本号" >&2
    exit 1
fi

if [[ -z "$PKG_ARCH" ]]; then
    case "$(uname -m)" in
        x86_64|amd64) PKG_ARCH="amd64" ;;
        aarch64|arm64) PKG_ARCH="arm64" ;;
        *)
            echo "错误: 不支持的本机架构 $(uname -m)，请通过 --arch 指定" >&2
            exit 1
            ;;
    esac
fi

if [[ $SKIP_BUILD -eq 0 ]]; then
    BUILD_ARGS=(build --release --locked --bin hoyo-launcher)
    if [[ $OFFLINE -eq 1 ]]; then
        BUILD_ARGS+=(--offline)
    fi
    echo "==> 编译 Release 二进制 (cargo ${BUILD_ARGS[*]})"
    cargo "${BUILD_ARGS[@]}"
fi

SRC_BIN="$ROOT_DIR/target/release/hoyo-launcher"
if [[ ! -f "$SRC_BIN" ]]; then
    echo "错误: 未找到编译产物 $SRC_BIN（请先移除 --skip-build 或执行 cargo build --release）" >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
STAGE_DIR="$OUT_DIR/stage"
trap 'rm -rf "$STAGE_DIR"' EXIT
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"

BIN_PATH="$STAGE_DIR/hoyo-launcher"
cp "$SRC_BIN" "$BIN_PATH"
chmod 0755 "$BIN_PATH"
if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$BIN_PATH" || true
fi

export VERSION RELEASE PKG_ARCH BIN_PATH

RENDERED_NFPM="$STAGE_DIR/nfpm.yaml"
awk -v bin="$BIN_PATH" '{ gsub(/\$\{BIN_PATH\}/, bin); print }' packaging/nfpm.yaml > "$RENDERED_NFPM"

echo "==> 开始打包 (version=${VERSION}, release=${RELEASE}, arch=${PKG_ARCH})"
for target in "${TARGETS[@]}"; do
    case "$target" in
        deb)  packager="deb" ;;
        rpm)  packager="rpm" ;;
        arch) packager="archlinux" ;;
    esac
    echo "  -> [$target] nfpm package -p $packager"
    nfpm package -f "$RENDERED_NFPM" -p "$packager" -t "$OUT_DIR"
done

(
    cd "$OUT_DIR"
    shopt -s nullglob
    FILES=(*.deb *.rpm *.pkg.tar.zst)
    if [[ ${#FILES[@]} -gt 0 ]]; then
        sha256sum "${FILES[@]}" > SHA256SUMS
        echo "==> 已生成校验文件 $OUT_DIR/SHA256SUMS"
        cat SHA256SUMS
    fi
)
