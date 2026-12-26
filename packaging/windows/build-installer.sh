#!/usr/bin/env bash
# 交叉编译 typemark 并打包成 Windows x64 安装程序（NSIS）。
#
# TYPEMARK_VARIANT=lite 打 lite 构建（没有 Word / PDF 导入导出与 Mermaid）：产物名加 -lite，
#   安装名与安装目录用 typemark-lite，可以和 full 版并装。
# 用法：packaging/windows/build-installer.sh [输出目录]
# 产物：typemark-v<版本>-windows-x64-setup.exe，
#       默认在 target/x86_64-pc-windows-gnu/release/bundle/ 下。
#
# 工具先在 PATH 里找，找不到再用 $TOOLCHAINS_DIR（默认 ~/toolchains）下解包好的：
#   mingw/usr/bin  x86_64-w64-mingw32-gcc、x86_64-w64-mingw32-windres（Arch 的 mingw-w64-* 包）
#   nsis/usr/bin   makensis，数据目录 nsis/usr/share/nsis（Debian 的 nsis、nsis-common 包）
# 另需：带 x86_64-pc-windows-gnu 标准库的 Rust（rustup target add x86_64-pc-windows-gnu；或把 rustup 的
#       官方工具链整个目录放到 $TOOLCHAINS_DIR/rust-* 下，不装 rustup 也能用）、rsvg-convert（librsvg）、
#       python3 + Pillow。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
TARGET=x86_64-pc-windows-gnu
TOOLCHAINS_DIR=${TOOLCHAINS_DIR:-$HOME/toolchains}
OUT_DIR=${1:-}   # 先记下输出目录（后面的 set -- 会覆盖脚本位置参数）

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
# 构建变体：full（默认）带 Word / PDF 导入导出与 Mermaid；lite 不带，二进制小几 MB
VARIANT=${TYPEMARK_VARIANT:-full}
case $VARIANT in
    full) SUFFIX=""; PRODUCT_NAME=typemark; PROGID=Typemark.Markdown; CARGO_FEATURES=() ;;
    lite) SUFFIX="-lite"; PRODUCT_NAME=typemark-lite; PROGID=TypemarkLite.Markdown; CARGO_FEATURES=(--no-default-features --features lite) ;;
    *) die "TYPEMARK_VARIANT 只能是 full 或 lite" ;;
esac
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
      VALUE "FileDescription", "${PRODUCT_NAME}"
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
# 选一个带 x86_64-pc-windows-gnu 标准库、且和这份标准库配套的 Rust：发行版自带的 rust 通常不带这个 target，
# 依次找 rustup 的、$TOOLCHAINS_DIR 下解包的完整工具链、PATH 里的。cargo 默认按 PATH 找 rustc，可能撞上
# 别的版本，所以用 RUSTC 固定成同一个。
# 光看 target 目录里有没有 libstd 不够：发行版自己编译的 rustc 配官方发布的 rust-std，版本号相同也会被
# 判成“不兼容的 rustc”（E0514），所以拿一个空函数按这个 target 真编一次。
RUSTC_BIN=${RUSTC_BIN:-}
if [ -z "$RUSTC_BIN" ]; then
    PROBE_DIR="$STAGE/probe"; mkdir -p "$PROBE_DIR"
    for r in "$HOME/.cargo/bin/rustc" "$TOOLCHAINS_DIR"/rust-*/bin/rustc "$(command -v rustc || true)"; do
        [ -n "$r" ] && [ -x "$r" ] || continue
        rm -f "$PROBE_DIR"/*
        if printf 'pub fn probe() {}\n' | "$r" --crate-type lib --crate-name probe --target "$TARGET" \
                --emit=metadata --out-dir "$PROBE_DIR" - >/dev/null 2>&1; then
            RUSTC_BIN=$r; break
        fi
    done
fi
[ -n "$RUSTC_BIN" ] || die "没有能编 $TARGET 的 Rust 工具链（rustup target add $TARGET，或把官方工具链解包到 $TOOLCHAINS_DIR/rust-*）"
[ -x "$(dirname "$RUSTC_BIN")/cargo" ] && CARGO=$(dirname "$RUSTC_BIN")/cargo || CARGO=$(command -v cargo)
export RUSTC="$RUSTC_BIN"
echo "使用 $("$CARGO" --version) + $("$RUSTC_BIN" --version)"

# ---- 着色器：gpui 0.3 的 d3d11 渲染器把 CSO 编进二进制 ----
# 官方流程要用 Windows 主机的 fxc.exe；这里用等价物：一个调用 D3DCompile 的迷你程序
# 在 Wine 下运行（Wine 自带的 d3dcompiler 支持本仓库用到的 SM5 profile），产物经
# GPUI_SHADERS_DIR 喂给 build.rs，摘要校验通过后内嵌进 exe，安装包无需携带 HLSL。
SHADERS_DIR="$STAGE/shaders"
mkdir -p "$SHADERS_DIR"
if [ "$(ls "$SHADERS_DIR"/*.cso 2>/dev/null | wc -l)" -ne 16 ]; then
    D3DLL_SRC=$(find ~/.cargo/registry/src -maxdepth 2 -type d -name 'gpui_renderer_d3d11-0.3.0' 2>/dev/null | head -1)
    HLSL=${GPUI_HLSL:-"$D3DLL_SRC/src/shaders.hlsl"}
    [ -n "$D3DLL_SRC" ] && [ -f "$HLSL" ] || die "找不到 gpui_renderer_d3d11 的 shaders.hlsl（先 cargo fetch）"
    if [ ! -x "$HOME/tmp/fxc/stub.exe" ]; then
        mkdir -p "$HOME/tmp/fxc"
        cat > "$HOME/tmp/fxc/stub.c" <<'STUB'
/* 迷你 fxc 替身：调用 D3DCompile 把 HLSL 编译成 CSO，在 Wine 下运行 */
#include <d3dcompiler.h>
#include <stdio.h>
#include <stdlib.h>
#include <windows.h>

int main(int argc, char **argv) {
    if (argc != 5) { fprintf(stderr, "usage: stub <entry> <profile> <in.hlsl> <out.cso>\n"); return 2; }
    FILE *f = fopen(argv[3], "rb");
    if (!f) { fprintf(stderr, "cannot open %s\n", argv[3]); return 1; }
    fseek(f, 0, SEEK_END); long n = ftell(f); fseek(f, 0, SEEK_SET);
    char *src = malloc(n + 1);
    if (fread(src, 1, n, f) != (size_t)n) { fprintf(stderr, "read failed\n"); return 1; }
    src[n] = 0; fclose(f);

    ID3DBlob *blob = NULL, *errs = NULL;
    HRESULT hr = D3DCompile(src, n, argv[3], NULL, NULL, argv[1], argv[2],
                            D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &blob, &errs);
    if (errs) {
        fprintf(stderr, "%.*s", (int)errs->lpVtbl->GetBufferSize(errs),
                (char *)errs->lpVtbl->GetBufferPointer(errs));
        errs->lpVtbl->Release(errs);
    }
    if (FAILED(hr)) { fprintf(stderr, "D3DCompile failed hr=0x%08lx\n", (unsigned long)hr); return 1; }
    FILE *o = fopen(argv[4], "wb");
    SIZE_T size = blob->lpVtbl->GetBufferSize(blob);
    fwrite(blob->lpVtbl->GetBufferPointer(blob), 1, size, o);
    fclose(o);
    blob->lpVtbl->Release(blob);
    printf("%s OK (%ld bytes)\n", argv[4], (long)size);
    return 0;
}
STUB
        x86_64-w64-mingw32-gcc -O2 -o "$HOME/tmp/fxc/stub.exe" "$HOME/tmp/fxc/stub.c" -ld3dcompiler_47
    fi
    command -v wine >/dev/null 2>&1 || die "缺少 wine（编译 D3D 着色器用）"
    export WINEPREFIX=${WINEPREFIX:-$HOME/tmp/fxc/pfx}
    # 新前缀第一次初始化时 wineboot 会联网下载 mono / gecko，编着色器用不到它们；不关掉的话
    # 离线或代理不通时会一直卡在初始化上
    export WINEDLLOVERRIDES=${WINEDLLOVERRIDES:-mscoree,mshtml=}
    ok=0
    for m in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
        for pair in "vertex vs" "fragment ps"; do
            set -- $pair; stage=$1; suffix=$2
            prof="${suffix}_5_0"
            # 首次调用要初始化前缀，给足时间；之后的调用几秒就完。卡住就直接报错，不无限等
            timeout 300 wine "$HOME/tmp/fxc/stub.exe" "${m}_${stage}" "$prof" "$HLSL" "$SHADERS_DIR/${m}_${suffix}.cso" >/dev/null 2>&1 \
                || die "着色器编译失败：${m}_${stage}（Wine 前缀 $WINEPREFIX；上一次初始化中断过的话删掉它再试）"
            [ -s "$SHADERS_DIR/${m}_${suffix}.cso" ] || die "着色器编译失败：${m}_${stage}"
            ok=$((ok+1))
        done
    done
    # build.rs 校验 sha256(shaders.hlsl 去掉 \r)
    python3 - "$HLSL" "$SHADERS_DIR/shaders.sha256" <<'PY'
import hashlib, sys
data = open(sys.argv[1], 'rb').read()
open(sys.argv[2], 'w').write(hashlib.sha256(data.replace(b'\r', b'')).hexdigest() + '\n')
PY
    echo "已编译 $ok 个 D3D 着色器（Wine + D3DCompile）"
fi
export GPUI_SHADERS_DIR="$SHADERS_DIR"

# ---- 交叉编译 ----
# 链接参数只传给最终的二进制（cargo rustc），不影响依赖的编译缓存。
"$CARGO" rustc --release --locked ${CARGO_FEATURES[@]+"${CARGO_FEATURES[@]}"} --target "$TARGET" --bin typemark \
    -- -C "link-arg=$RES_DIR/typemark.res.o"

EXE="$ROOT/target/$TARGET/release/typemark.exe"
x86_64-w64-mingw32-objdump -h "$EXE" | grep -q '\.rsrc' || die "typemark.exe 没有 .rsrc 段，资源没有链接进去"

# ---- 暂存要打进安装包的文件 ----
# 着色器已编进 exe（GPUI_SHADERS_DIR），安装包只需 exe 与许可文件
cp "$EXE" "$STAGE/"
cp "$ROOT/LICENSE" "$STAGE/"
sed "s/@VERSION@/$VERSION/g" "$ROOT/packaging/windows/使用说明-Windows.txt" > "$STAGE/使用说明-Windows.txt"

# ---- NSIS ----
[ -n "$OUT_DIR" ] || OUT_DIR=$ROOT/target/$TARGET/release/bundle
mkdir -p "$OUT_DIR"
OUT="$OUT_DIR/typemark-v$VERSION-windows-x64$SUFFIX-setup.exe"
"$MAKE_NSIS" -V2 -NOCD -INPUTCHARSET UTF8 \
    -DVERSION="$VERSION" -DVERSION4="$VERSION4" -DCOPYRIGHT="$COPYRIGHT" \
    -DPRODUCT_NAME="$PRODUCT_NAME" -DPRODUCT_PROGID="$PROGID" -DOUT_NAME="$(basename "$OUT")" \
    -DSTAGE="$STAGE" -DOUTPUT="$OUT" \
    "$ROOT/packaging/windows/installer.nsi"

echo
echo "安装包：$OUT"
echo "SHA256：$(sha256sum "$OUT" | cut -d' ' -f1)"
