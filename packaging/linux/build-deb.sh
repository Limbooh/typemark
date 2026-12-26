#!/usr/bin/env bash
# 把 typemark 打成 Debian 系的 .deb，输出到 target/release/bundle/：
#   typemark_<版本>_amd64.deb
# 装到 /usr：二进制、桌面入口、hicolor 全尺寸图标、mime 关联（.md 可选打开程序）。
# 不用 dpkg-deb（Arch 上没有）：deb 是 ar 归档，binutils 的 ar 就能拼，顺序固定
# debian-binary → control.tar.gz → data.tar.gz。
#
# 二进制来源与 build-installer.sh 相同：默认本机 cargo；TYPEMARK_GLIBC=2.31 用 zigbuild；
# TYPEMARK_BIN 直接给现成二进制。依赖在 control 里按 ldd 生成（见下）。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
source "$ROOT/packaging/render-icons.sh"

die() { echo "错误：$*" >&2; exit 1; }
command -v rsvg-convert >/dev/null 2>&1 || die "缺少 rsvg-convert（librsvg）"
command -v ar >/dev/null 2>&1 || die "缺少 ar（binutils）"

VERSION=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
[ -n "$VERSION" ] || die "无法从 Cargo.toml 读取版本号"

TRIPLE=x86_64-unknown-linux-gnu
if [ -n "${TYPEMARK_BIN:-}" ]; then
    EXE=$(readlink -f "$TYPEMARK_BIN")
elif [ -n "${TYPEMARK_GLIBC:-}" ]; then
    case $TYPEMARK_GLIBC in
        [0-9]*.[0-9]*) ;;
        *) die "TYPEMARK_GLIBC 要写成 主版本.次版本，例如 2.31" ;;
    esac
    command -v cargo-zigbuild >/dev/null 2>&1 || die "缺少 cargo-zigbuild（cargo install cargo-zigbuild），另需 zig"
    RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Clink-arg=-Wl,--allow-shlib-undefined" \
        cargo zigbuild --release --locked --target "$TRIPLE.$TYPEMARK_GLIBC"
    EXE="$ROOT/target/$TRIPLE/release/typemark"
else
    cargo build --release --locked
    EXE="$ROOT/target/release/typemark"
fi
[ -x "$EXE" ] || die "找不到可执行文件 $EXE"

GLIBC_MIN=$({ objdump -T "$EXE" 2>/dev/null || llvm-objdump -T "$EXE" 2>/dev/null; } \
    | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sed 's/GLIBC_//' | sort -Vu | tail -n 1)
[ -n "$GLIBC_MIN" ] || die "读不出 $EXE 要求的 glibc 版本（需要 objdump 或 llvm-objdump）"

# 依赖按 ldd 的动态库名对照 Debian 包名手工映射（这份二进制只连这几个系统库；
# fontconfig / freetype / wgpu 的 Vulkan 在 gpui 里是静态链或 dlopen，进 Depends 会装不上也没用）
DEPENDS="libc6 (>= $GLIBC_MIN), libxau6, libxcb1, libxdmcp6, libxkbcommon0, libxkbcommon-x11-0"
RECOMMENDS="libvulkan1"
SUGGESTS="mesa-vulkan-drivers | nvidia-vulkan-icd, fonts-noto-cjk"

STAGE=$(mktemp -d /tmp/typemark-deb.XXXXXX)
trap 'rm -rf "$STAGE"' EXIT
CTRL="$STAGE/control"; DATA="$STAGE/data"
mkdir -p "$CTRL/DEBIAN" \
    "$DATA/usr/bin" "$DATA/usr/share/applications" "$DATA/usr/share/metainfo" \
    "$DATA/usr/share/doc/typemark" "$DATA/usr/share/mime/packages"

install -m755 "$EXE" "$DATA/usr/bin/typemark"
# 仓库里的 desktop 文件是模板（Exec 按 /usr/local 写的），包里装在 /usr/bin
sed 's|^Exec=.*|Exec=/usr/bin/typemark %f|' "$ROOT/docs/typemark.desktop" > "$DATA/usr/share/applications/typemark.desktop"
install -m644 "$ROOT/packaging/linux/typemark-markdown.xml" "$DATA/usr/share/mime/packages/typemark-markdown.xml"
install -m644 "$ROOT/LICENSE" "$DATA/usr/share/doc/typemark/copyright"
render_icons "$ROOT/docs/typemark.svg" "$STAGE"
for s in 16 22 24 32 48 64 128 256; do
    mkdir -p "$DATA/usr/share/icons/hicolor/${s}x${s}/apps"
    install -m644 "$STAGE/icon-$s.png" "$DATA/usr/share/icons/hicolor/${s}x${s}/apps/typemark.png"
done
mkdir -p "$DATA/usr/share/icons/hicolor/scalable/apps"
install -m644 "$ROOT/docs/typemark.svg" "$DATA/usr/share/icons/hicolor/scalable/apps/typemark.svg"

cat > "$CTRL/DEBIAN/control" <<CONTROL
Package: typemark
Version: $VERSION
Section: text
Priority: optional
Architecture: amd64
Depends: $DEPENDS
Recommends: $RECOMMENDS
Suggests: $SUGGESTS
Maintainer: limbooh <limbooh@noreply.gitee.com>
Homepage: https://gitee.com/limbooh/typemark
Description: GPU-rendered Markdown reader and Live Preview editor
 Typora-style reading with Obsidian-style in-place editing: GPUI (Zed's UI
 framework) renders on the GPU with no browser engine; Mermaid diagrams and
 code highlighting are pure Rust; LaTeX formulas are typeset locally (typst).
 Converts Markdown to PDF / HTML / Word and back without a window, and works
 as an MCP server for AI assistants. Chinese and English UI.
CONTROL

cat > "$CTRL/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications || true
fi
if command -v update-mime-database >/dev/null 2>&1; then
    update-mime-database /usr/share/mime || true
fi
if command -v update-icon-cache >/dev/null 2>&1; then
    update-icon-cache -q -t /usr/share/icons/hicolor || true
fi
POSTINST
chmod 755 "$CTRL/DEBIAN/postinst"

# 归档内容全部属 root，gzip 不带时间戳，文件时间统一取二进制的构建时间：同一份二进制重打出同样的包。
# control 归档里 control、postinst 直接在根上（不能带 DEBIAN/ 这一层），dpkg 才认
printf '2.0\n' > "$STAGE/debian-binary"    # deb 格式版本号，dpkg 认包先看它
MTIME="--mtime=@$(stat -c %Y "$EXE")"
tar --sort=name --owner=0 --group=0 --numeric-owner $MTIME -cf - -C "$CTRL/DEBIAN" . | gzip -n > "$STAGE/control.tar.gz"
tar --sort=name --owner=0 --group=0 --numeric-owner $MTIME -cf - -C "$DATA" usr | gzip -n > "$STAGE/data.tar.gz"
BUNDLE="$ROOT/target/release/bundle"
mkdir -p "$BUNDLE"
DEB="$BUNDLE/typemark_${VERSION}_amd64.deb"
ar -r -D "$DEB" "$STAGE/debian-binary" "$STAGE/control.tar.gz" "$STAGE/data.tar.gz"

echo
echo "deb 包：$DEB（Depends: $DEPENDS）"
echo "SHA256："
sha256sum "$DEB" | sed "s|$BUNDLE/||"
