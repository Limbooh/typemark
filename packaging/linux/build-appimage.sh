#!/usr/bin/env bash
# 把 typemark 打成 AppImage，输出到 target/release/bundle/：
#   typemark-v<版本>-linux-x64.AppImage
# TYPEMARK_VARIANT=lite 打 lite 构建，产物名加 -lite。AppStream 元数据随包
# （packaging/linux/typemark.metainfo.xml）。
# 需要 appimagetool（https://github.com/AppImage/appimagetool 的 continuous 版），默认在
# ~/toolchains/appimage/appimagetool-x86_64.AppImage，可用 APPIMAGETOOL 覆盖；
# 无 FUSE 时用 APPIMAGE_EXTRACT_AND_RUN=1 运行它。
# 二进制来源与 build-installer.sh 相同：默认本机 cargo；TYPEMARK_GLIBC=2.31 用 zigbuild；
# TYPEMARK_BIN 直接给现成二进制。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
source "$ROOT/packaging/render-icons.sh"

die() { echo "错误：$*" >&2; exit 1; }
command -v rsvg-convert >/dev/null 2>&1 || die "缺少 rsvg-convert（librsvg）"

APPIMAGETOOL="${APPIMAGETOOL:-$HOME/toolchains/appimage/appimagetool-x86_64.AppImage}"
[ -f "$APPIMAGETOOL" ] || die "缺少 appimagetool：$APPIMAGETOOL（下载后放到那里，或用 APPIMAGETOOL= 指路径）"
# type2 runtime（AppImage 的 ELF 前缀）：appimagetool 默认现场从 GitHub 下载，离线/代理不稳时用本地这份
RUNTIME="${RUNTIME:-$HOME/toolchains/appimage/runtime-x86_64}"
[ -f "$RUNTIME" ] && APPIMAGETOOL_ARGS+=("--runtime-file" "$RUNTIME")
: "${APPIMAGE_EXTRACT_AND_RUN:=1}"
export APPIMAGE_EXTRACT_AND_RUN

VERSION=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
[ -n "$VERSION" ] || die "无法从 Cargo.toml 读取版本号"

# 构建变体：full（默认）带 Word / PDF 导入导出与 Mermaid；lite 不带，二进制小几 MB，产物名加 -lite。
# 两种变体先后构建时二进制落在同一个输出路径上，构建完一种就用 TYPEMARK_BIN 指着它去打包另一种。
VARIANT=${TYPEMARK_VARIANT:-full}
case $VARIANT in
    full) SUFFIX=""; CARGO_FEATURES=() ;;
    lite) SUFFIX="-lite"; CARGO_FEATURES=(--no-default-features --features lite) ;;
    *) die "TYPEMARK_VARIANT 只能是 full 或 lite" ;;
esac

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
        cargo zigbuild --release --locked ${CARGO_FEATURES[@]+"${CARGO_FEATURES[@]}"} --target "$TRIPLE.$TYPEMARK_GLIBC"
    EXE="$ROOT/target/$TRIPLE/release/typemark"
else
    cargo build --release --locked ${CARGO_FEATURES[@]+"${CARGO_FEATURES[@]}"}
    EXE="$ROOT/target/release/typemark"
fi
[ -x "$EXE" ] || die "找不到可执行文件 $EXE"

STAGE=$(mktemp -d /tmp/typemark-appimage.XXXXXX)
trap 'rm -rf "$STAGE"' EXIT
APPDIR="$STAGE/typemark.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/metainfo"

install -m755 "$EXE" "$APPDIR/usr/bin/typemark"
# AppDir 里的 desktop 文件 Exec 指向 AppImage 内部的启动名（AppRun 转发后是 typemark 本身）
sed 's|^Exec=.*|Exec=typemark %f|' "$ROOT/docs/typemark.desktop" > "$APPDIR/typemark.desktop"
render_icons "$ROOT/docs/typemark.svg" "$STAGE"
install -m644 "$STAGE/icon-256.png" "$APPDIR/typemark.png"
ln -sf typemark.png "$APPDIR/.DirIcon"
for s in 16 22 24 32 48 64 128 256; do
    mkdir -p "$APPDIR/usr/share/icons/hicolor/${s}x${s}/apps"
    install -m644 "$STAGE/icon-$s.png" "$APPDIR/usr/share/icons/hicolor/${s}x${s}/apps/typemark.png"
done
mkdir -p "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m644 "$ROOT/docs/typemark.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/typemark.svg"
# AppStream 元数据:与 deb / rpm / 安装程序装的是同一份
install -m644 "$ROOT/packaging/linux/typemark.metainfo.xml" "$APPDIR/usr/share/metainfo/typemark.metainfo.xml"

cat > "$APPDIR/AppRun" <<APPRUN
#!/bin/sh
HERE=\$(dirname "\$(readlink -f "\$0")")
exec "\$HERE/usr/bin/typemark" "\$@"
APPRUN
chmod 755 "$APPDIR/AppRun"

BUNDLE="$ROOT/target/release/bundle"
mkdir -p "$BUNDLE"
OUT="$BUNDLE/typemark-v$VERSION-linux-x64$SUFFIX.AppImage"
"$APPIMAGETOOL" "${APPIMAGETOOL_ARGS[@]}" --comp zstd -n --no-check-permissions "$APPDIR" "$OUT"

echo
echo "AppImage：$OUT"
echo "SHA256："
sha256sum "$OUT" | sed "s|$BUNDLE/||"
