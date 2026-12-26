#!/usr/bin/env bash
# 把 typemark 打成 Linux x86_64 的两种发行物，输出到 target/release/bundle/：
#   typemark-v<版本>-linux-x64-setup.run  自解压安装程序：装二进制、桌面入口、图标，
#                                         并把 .md 的默认打开程序设为 typemark
#   typemark-v<版本>-linux-x64.tar.gz      免安装压缩包：程序、README、docs，另有桌面入口、图标、
#                                         MIME 与 AppStream 元数据（发行版打包从它取文件）
#
# TYPEMARK_VARIANT=lite 打 lite 构建（没有 Word / PDF 导入导出与 Mermaid），产物名加 -lite；
# AppStream 元数据（packaging/linux/typemark.metainfo.xml）随安装程序装到 <数据目录>/metainfo。
# 二进制来源，三选一：
#   默认                         本机 cargo build，只能在 glibc 不旧于本机的系统上运行
#   TYPEMARK_GLIBC=2.31          cargo zigbuild，可在该 glibc 及更新的系统上运行（Ubuntu 20.04 /
#                                Debian 11 / RHEL 9 起），需要 zig 与 cargo-zigbuild
#   TYPEMARK_BIN=/path/to/typemark  直接用已编译好的二进制
# 另需：objdump 或 llvm-objdump（读出二进制要求的 glibc 版本）、rsvg-convert（librsvg，图标）。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
source "$ROOT/packaging/render-icons.sh"

die() { echo "错误：$*" >&2; exit 1; }
command -v rsvg-convert >/dev/null 2>&1 || die "缺少 rsvg-convert（librsvg）"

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
    # 本机系统库（如 libxkbcommon）自身引用了更新的 glibc 符号，lld 会因此拒绝链接；
    # 运行时用的是目标系统自己的库，放行这项静态检查
    RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Clink-arg=-Wl,--allow-shlib-undefined" \
        cargo zigbuild --release --locked ${CARGO_FEATURES[@]+"${CARGO_FEATURES[@]}"} --target "$TRIPLE.$TYPEMARK_GLIBC"
    EXE="$ROOT/target/$TRIPLE/release/typemark"
else
    cargo build --release --locked ${CARGO_FEATURES[@]+"${CARGO_FEATURES[@]}"}
    EXE="$ROOT/target/release/typemark"
fi
[ -x "$EXE" ] || die "找不到可执行文件 $EXE"

# 安装程序据此判断本机 glibc 够不够新：取二进制引用的最高 glibc 符号版本
GLIBC_MIN=$({ objdump -T "$EXE" 2>/dev/null || llvm-objdump -T "$EXE" 2>/dev/null; } \
    | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sed 's/GLIBC_//' | sort -Vu | tail -n 1)
[ -n "$GLIBC_MIN" ] || die "读不出 $EXE 要求的 glibc 版本（需要 objdump 或 llvm-objdump）"

BUNDLE="$ROOT/target/release/bundle"
mkdir -p "$BUNDLE"
STAGE=$(mktemp -d /tmp/typemark-linux.XXXXXX)
trap 'rm -rf "$STAGE"' EXIT

# ---- 安装包内容 ----
cp "$EXE" "$STAGE/typemark"
cp "$ROOT/docs/typemark.desktop" "$ROOT/packaging/linux/typemark-markdown.xml" "$ROOT/LICENSE" "$STAGE/"
render_icons "$ROOT/docs/typemark.svg" "$STAGE"
for s in 16 22 24 32 48 64 128 256; do
    mkdir -p "$STAGE/icons/${s}x${s}/apps"
    mv "$STAGE/icon-$s.png" "$STAGE/icons/${s}x${s}/apps/typemark.png"
done
mkdir -p "$STAGE/icons/scalable/apps"
cp "$ROOT/docs/typemark.svg" "$STAGE/icons/scalable/apps/typemark.svg"
cp "$ROOT/packaging/linux/typemark.metainfo.xml" "$STAGE/"
if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$STAGE/typemark.desktop" || die "desktop 文件未通过校验"
fi
# gzip 不带时间戳、文件时间统一取二进制的构建时间：同一份二进制重打出同样的包
MTIME="--mtime=@$(stat -c %Y "$EXE")"
tar -cf - -C "$STAGE" --sort=name --owner=0 --group=0 --numeric-owner $MTIME \
    typemark typemark.desktop typemark-markdown.xml typemark.metainfo.xml icons LICENSE \
    | gzip -n > "$STAGE/payload.tar.gz"

# ---- 自解压安装程序：安装脚本在前，第 ARCHIVE_LINE 行起是 tar 包 ----
template="$ROOT/packaging/linux/setup.sh"
sha=$(sha256sum "$STAGE/payload.tar.gz" | cut -d' ' -f1)
archive_line=$(( $(wc -l < "$template") + 1 ))
sed -e "s|@VERSION@|$VERSION|g" -e "s|@GLIBC_MIN@|$GLIBC_MIN|g" -e "s|@ARCHIVE_SHA256@|$sha|g" \
    -e "s|@ARCHIVE_LINE@|$archive_line|g" "$template" > "$STAGE/setup.run"
grep -q '@[A-Z_]*@' "$STAGE/setup.run" && die "安装脚本里还有未替换的占位符"
cat "$STAGE/payload.tar.gz" >> "$STAGE/setup.run"
RUN="$BUNDLE/typemark-v$VERSION-linux-x64$SUFFIX-setup.run"
cp "$STAGE/setup.run" "$RUN"
chmod 755 "$RUN"

# ---- 免安装压缩包 ----
# 除了程序和使用说明，带上桌面入口、图标、MIME 与 AppStream 元数据：发行版打包
# （Arch 的 PKGBUILD、rpm 的 spec、Flatpak 的 manifest）都从这一个包里取文件，不用现场渲染图标
P="$STAGE/portable"
mkdir -p "$P/docs" "$P/icons/hicolor/scalable/apps"
cp "$EXE" "$P/typemark"
cp "$ROOT/README.md" "$ROOT/LICENSE" "$P/"
cp -r "$ROOT/docs/." "$P/docs/"
cp "$ROOT/packaging/linux/typemark.metainfo.xml" "$ROOT/packaging/linux/typemark-markdown.xml" "$P/"
for s in 16 22 24 32 48 64 128 256; do
    mkdir -p "$P/icons/hicolor/${s}x${s}/apps"
    cp "$STAGE/icons/${s}x${s}/apps/typemark.png" "$P/icons/hicolor/${s}x${s}/apps/"
done
cp "$ROOT/docs/typemark.svg" "$P/icons/hicolor/scalable/apps/"
TAR="$BUNDLE/typemark-v$VERSION-linux-x64$SUFFIX.tar.gz"
tar -cf - -C "$P" --sort=name --owner=0 --group=0 --numeric-owner $MTIME \
    typemark README.md LICENSE docs icons typemark.metainfo.xml typemark-markdown.xml \
    | gzip -n > "$TAR"

echo
echo "安装程序：$RUN（二进制要求 glibc >= $GLIBC_MIN）"
echo "免安装包：$TAR"
echo "SHA256："
sha256sum "$RUN" "$TAR" | sed "s|$BUNDLE/||"
