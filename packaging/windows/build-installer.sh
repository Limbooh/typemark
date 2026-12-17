#!/usr/bin/env bash
# 交叉编译 typemark 并打包成 Windows x64 安装程序（NSIS）。
#
# 用法：packaging/windows/build-installer.sh [输出目录]
# 产物：typemark-v<版本>-windows-x64-setup.exe，
#       默认在 target/x86_64-pc-windows-gnu/release/bundle/ 下。
#
# 工具先在 PATH 里找，找不到再用 $TOOLCHAINS_DIR（默认 ~/toolchains）下解包好的：
#   mingw/usr/bin  x86_64-w64-mingw32-gcc、x86_64-w64-mingw32-windres（Arch 的 mingw-w64-* 包）
#   nsis/usr/bin   makensis，数据目录 nsis/usr/share/nsis（Debian 的 nsis、nsis-common 包）
# 另需：带 x86_64-pc-windows-gnu 标准库的 Rust（rustup target add x86_64-pc-windows-gnu）、
#       rsvg-convert（librsvg）、python3 + Pillow。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
TARGET=x86_64-pc-windows-gnu
TOOLCHAINS_DIR=${TOOLCHAINS_DIR:-$HOME/toolchains}

die() { echo "错误：$*" >&2; exit 1; }

# ---- 工具 ----
# 链接器按 PATH 查找 x86_64-w64-mingw32-gcc，所以用户空间的 mingw 目录要进 PATH
MINGW_BIN="$TOOLCHAINS_DIR/mingw/usr/bin"
if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 && [ -x "$MINGW_BIN/x86_64-w64-mingw32-gcc" ]; then
    export PATH="$MINGW_BIN:$PATH"
fi
for t in x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres x86_64-w64-mingw32-objdump rsvg-convert; do
    command -v "$t" >/dev/null 2>&1 || die "缺少 $t"
done
python3 -c 'import PIL' 2>/dev/null || die "缺少 Pillow（python3-pillow）"

if [ -z "${MAKE_NSIS:-}" ]; then
    if command -v makensis >/dev/null 2>&1; then
        MAKE_NSIS=$(command -v makensis)
    elif [ -x "$TOOLCHAINS_DIR/nsis/usr/bin/makensis" ]; then
        MAKE_NSIS="$TOOLCHAINS_DIR/nsis/usr/bin/makensis"
        # 解包版 makensis 编译时写死的数据目录是 /usr/share/nsis，用环境变量指到解包位置
        export NSISDIR="$TOOLCHAINS_DIR/nsis/usr/share/nsis"
    else
        die "缺少 makensis（NSIS 3）"
    fi
fi

# ---- 版本 ----
VERSION=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
[ -n "$VERSION" ] || die "无法从 Cargo.toml 读取版本号"
# PE 的版本号固定四段：0.1.0 → 0.1.0.0
VERSION4=$VERSION
while [ "$(IFS=.; set -- $VERSION4; echo $#)" -lt 4 ]; do VERSION4="$VERSION4.0"; done
[[ $VERSION4 =~ ^[0-9]+(\.[0-9]+){3}$ ]] || die "版本号 $VERSION 写不成四段数字的 PE 版本号"
COPYRIGHT=$(grep -m1 '^Copyright' "$ROOT/LICENSE" || true)
[ -n "$COPYRIGHT" ] || die "无法从 LICENSE 读取版权信息"

# ---- 暂存目录 ----
STAGE=$(mktemp -d /tmp/typemark-win.XXXXXX)
trap 'rm -rf "$STAGE"' EXIT

# ---- 图标：各尺寸 PNG 合成多尺寸 .ico ----
source "$ROOT/packaging/render-icons.sh"
render_icons "$ROOT/docs/typemark.svg" "$STAGE"
# ICO 的帧全部用未压缩 BMP（PNG 压缩帧 windres 和旧系统不一定认）
python3 - "$STAGE" <<'PY'
import sys
from pathlib import Path
from PIL import Image

stage = Path(sys.argv[1])
sizes = (16, 24, 32, 48, 64, 128, 256)
frames = sorted(
    (Image.open(stage / f"icon-{s}.png").convert("RGBA") for s in sizes),
    key=lambda f: f.size,
    reverse=True,
)
frames[0].save(
    stage / "typemark.ico",
    format="ICO",
    append_images=frames[1:],
    sizes=[(s, s) for s in sizes],
    bitmap_format="bmp",
)
PY

# ---- PE 资源：图标（gpui 按“资源 ID 1”取窗口图标）+ 版本信息 ----
# 这版 windres 不认 VOS_NT_WINDOWS32 / VFT_APP 这类命名常量，只能写数值
cat > "$STAGE/typemark.rc" <<EOF
1 ICON "typemark.ico"
1 VERSIONINFO
FILEVERSION ${VERSION4//./,}
PRODUCTVERSION ${VERSION4//./,}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "fuqiangnian"
      VALUE "FileDescription", "typemark"
      VALUE "FileVersion", "${VERSION4}"
      VALUE "InternalName", "typemark"
      VALUE "OriginalFilename", "typemark.exe"
      VALUE "ProductName", "typemark"
      VALUE "ProductVersion", "${VERSION}"
      VALUE "LegalCopyright", "${COPYRIGHT}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
EOF
# 资源对象的路径会出现在 rustc 参数里：按内容哈希固定放在 target 下，内容不变时 cargo 才能复用缓存
RES_INPUT=$(cat "$ROOT/docs/typemark.svg" "$ROOT/LICENSE"; echo "$VERSION4")
RES_DIR="$ROOT/target/$TARGET/release/winres-$(printf '%s' "$RES_INPUT" | sha256sum | cut -c1-12)"
find "$ROOT/target/$TARGET/release" -maxdepth 1 -name 'winres-*' ! -name "$(basename "$RES_DIR")" -exec rm -rf {} + 2>/dev/null || true
mkdir -p "$RES_DIR"
x86_64-w64-mingw32-windres -I "$STAGE" -i "$STAGE/typemark.rc" -O coff -o "$RES_DIR/typemark.res.o"

# ---- 交叉编译 ----
# 选一个带 x86_64-pc-windows-gnu 标准库的 Rust：发行版自带的 rust 通常不带这个 target，优先用 rustup 的。
# cargo 默认按 PATH 找 rustc，可能撞上别的版本，所以用 RUSTC 固定成同一个。
RUSTC_BIN=${RUSTC_BIN:-}
if [ -z "$RUSTC_BIN" ]; then
    for r in "$HOME/.cargo/bin/rustc" "$(command -v rustc || true)"; do
        [ -n "$r" ] && [ -x "$r" ] || continue
        libdir=$("$r" --print target-libdir --target "$TARGET" 2>/dev/null || true)
        if [ -n "$libdir" ] && ls "$libdir"/libstd-*.rlib >/dev/null 2>&1; then RUSTC_BIN=$r; break; fi
    done
fi
[ -n "$RUSTC_BIN" ] || die "没有带 $TARGET 标准库的 Rust 工具链（rustup target add $TARGET）"
[ -x "$(dirname "$RUSTC_BIN")/cargo" ] && CARGO=$(dirname "$RUSTC_BIN")/cargo || CARGO=$(command -v cargo)
export RUSTC="$RUSTC_BIN"
echo "使用 $("$CARGO" --version) + $("$RUSTC_BIN" --version)"

cd "$ROOT"
# release 档要打开 debug_assertions：不开的话 gpui 要用 fxc.exe 预编译的着色器（只有 Windows 主机上才有），
# 交叉编译拿不到；打开后改为启动时从 exe 旁的 .hlsl 运行时编译，所以安装包要带上这些文件。
# 链接参数只传给最终的二进制（cargo rustc），不影响依赖的编译缓存。
"$CARGO" rustc --release --locked --target "$TARGET" --bin typemark \
    --config 'profile.release.debug-assertions=true' -- -C "link-arg=$RES_DIR/typemark.res.o"

EXE="$ROOT/target/$TARGET/release/typemark.exe"
x86_64-w64-mingw32-objdump -h "$EXE" | grep -q '\.rsrc' || die "typemark.exe 没有 .rsrc 段，资源没有链接进去"

# ---- 暂存要打进安装包的文件 ----
# src/platform/windows/*.hlsl 必须和 exe 同层：运行时从 exe 旁边读着色器
cp "$EXE" "$STAGE/"
mkdir -p "$STAGE/src/platform/windows"
cp "$ROOT"/vendor/gpui/src/platform/windows/*.hlsl "$STAGE/src/platform/windows/"
cp "$ROOT/LICENSE" "$STAGE/"
sed "s/@VERSION@/$VERSION/g" "$ROOT/packaging/windows/使用说明-Windows.txt" > "$STAGE/使用说明-Windows.txt"

# ---- NSIS ----
OUT_DIR=${1:-$ROOT/target/$TARGET/release/bundle}
mkdir -p "$OUT_DIR"
OUT="$OUT_DIR/typemark-v$VERSION-windows-x64-setup.exe"
"$MAKE_NSIS" -V2 -NOCD -INPUTCHARSET UTF8 \
    -DVERSION="$VERSION" -DVERSION4="$VERSION4" -DCOPYRIGHT="$COPYRIGHT" \
    -DSTAGE="$STAGE" -DOUTPUT="$OUT" \
    "$ROOT/packaging/windows/installer.nsi"

echo
echo "安装包：$OUT"
echo "SHA256：$(sha256sum "$OUT" | cut -d' ' -f1)"
