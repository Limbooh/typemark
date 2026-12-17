# 把 SVG 图标渲染成各尺寸的 PNG，供 Windows 的 .ico 和 Linux 的 hicolor 图标目录共用。
# 用法：source 本文件后调用 render_icons <svg> <输出目录>，生成 <输出目录>/icon-<边长>.png
render_icons() {
    local svg=$1 out=$2 s
    for s in 16 22 24 32 48 64 128 256; do
        rsvg-convert -w "$s" -h "$s" "$svg" -o "$out/icon-$s.png"
    done
}
