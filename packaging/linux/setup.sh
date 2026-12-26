#!/bin/sh
# typemark 自解压安装程序（Linux x86_64）：第 ARCHIVE_LINE 行之前是本脚本，之后是 gzip 压缩的 tar 包。
# 由 packaging/linux/build-installer.sh 生成，@…@ 占位符在构建时替换。

VERSION='@VERSION@'
GLIBC_MIN='@GLIBC_MIN@'
ARCHIVE_LINE='@ARCHIVE_LINE@'
ARCHIVE_SHA256='@ARCHIVE_SHA256@'

DESKTOP_ID=typemark.desktop
MIME_TYPES='text/markdown text/x-markdown'
ICON_SIZES='16 22 24 32 48 64 128 256'

say()  { printf '%s\n' "$*"; }
warn() { printf '警告：%s\n' "$*" >&2; }
die()  { printf '错误：%s\n' "$*" >&2; exit 1; }

# 无论用 ./x.run 还是 sh x.run 启动，都拿到脚本的绝对路径（解包要读它自身）
SELF=$0
case $SELF in
    */*) ;;
    *) SELF=$(command -v -- "$0" 2>/dev/null || printf '%s' "$0") ;;
esac
case $SELF in
    /*) ;;
    *) SELF=$PWD/$SELF ;;
esac

usage() {
    cat <<EOF
typemark $VERSION 安装程序（Linux x86_64）

用法：$SELF [选项]

  （不带选项）在终端里运行会询问安装范围；否则 root 装到 /usr/local、普通用户装到 ~/.local
  --user            装到当前用户目录 ~/.local，不需要 root
  --system          装到 /usr/local，所有用户可用（需要 root）
  --prefix 目录     自定义安装位置
  --no-associate    不把 .md 的默认打开程序设为 typemark
  --uninstall       卸载（用同样的 --user / --system / --prefix 指定范围）
  -h, --help        显示本说明
  --version         显示版本
EOF
}

am_root() { [ "$(id -u)" = 0 ]; }

# ---------- 发行版识别 ----------
# ID 是 ubuntu / fedora / arch 这类标识，ID_LIKE 给出所属家族；包名按家族取，安装命令看实际装了哪个包管理器
detect_distro() {
    OS_NAME=$(grep -s '^PRETTY_NAME=' /etc/os-release | cut -d= -f2- | tr -d '"')
    OS_ID=$(grep -s '^ID=' /etc/os-release | cut -d= -f2- | tr -d '"')
    OS_LIKE=$(grep -s '^ID_LIKE=' /etc/os-release | cut -d= -f2- | tr -d '"')
    case " $OS_ID $OS_LIKE " in
        *arch*) FAMILY=arch ;;
        *debian* | *ubuntu*) FAMILY=debian ;;
        *rhel* | *fedora* | *centos*) FAMILY=rhel ;;
        *) FAMILY=other ;;
    esac
    PM=
    for c in 'apt install:apt-get' 'dnf install:dnf' 'yum install:yum' 'zypper install:zypper' 'pacman -S:pacman'; do
        if command -v "${c#*:}" >/dev/null 2>&1; then PM=${c%%:*}; break; fi
    done
    [ -n "$PM" ] || PM='<包管理器> install'
    [ -n "$OS_NAME" ] || OS_NAME=$OS_ID
}

# 同一个库在各发行版家族里包名不同
pkg_name() {
    case $1 in
        vulkan) case $FAMILY in debian) echo libvulkan1 ;; arch) echo vulkan-icd-loader ;; *) echo vulkan-loader ;; esac ;;
        vulkan-driver) case $FAMILY in arch) echo 'vulkan-radeon vulkan-intel' ;; *) echo mesa-vulkan-drivers ;; esac ;;
        wayland) case $FAMILY in debian) echo libwayland-client0 ;; *) echo wayland ;; esac ;;
        xkbcommon) case $FAMILY in debian) echo libxkbcommon0 ;; *) echo libxkbcommon ;; esac ;;
        xkbcommon-x11) case $FAMILY in debian) echo libxkbcommon-x11-0 ;; *) echo libxkbcommon-x11 ;; esac ;;
        xcb) case $FAMILY in debian) echo libxcb1 ;; *) echo libxcb ;; esac ;;
        xcb-xkb) case $FAMILY in debian) echo libxcb-xkb1 ;; *) echo libxcb ;; esac ;;
        xau) case $FAMILY in debian) echo libxau6 ;; *) echo libXau ;; esac ;;
        xdmcp) case $FAMILY in debian) echo libxdmcp6 ;; *) echo libXdmcp ;; esac ;;
        *) echo "$1" ;;
    esac
}

# 运行所需的共享库：前六项由动态链接器直接加载，后两项在启动时 dlopen
LINKED_LIBS='libxcb.so.1 libxcb-xkb.so.1 libXau.so.6 libXdmcp.so.6 libxkbcommon.so.0 libxkbcommon-x11.so.0'
LOADED_LIBS='libwayland-client.so.0 libvulkan.so.1'

lib_key() {
    case $1 in
        libxcb-xkb.so.1) echo xcb-xkb ;;
        libxcb.so.1) echo xcb ;;
        libXau.so.6) echo xau ;;
        libXdmcp.so.6) echo xdmcp ;;
        libxkbcommon-x11.so.0) echo xkbcommon-x11 ;;
        libxkbcommon.so.0) echo xkbcommon ;;
        libwayland-client.so.0) echo wayland ;;
        libvulkan.so.1) echo vulkan ;;
    esac
}

# Arch 不维护 ldconfig 缓存，直接到常见目录里找
find_lib() {
    for d in /usr/lib/x86_64-linux-gnu /usr/lib64 /usr/lib /lib/x86_64-linux-gnu /lib64 /usr/local/lib; do
        [ -e "$d/$1" ] && return 0
    done
    return 1
}

# 缺库只提醒、不拦：给出当前发行版的安装命令
check_libs() {
    missing=
    ldd_out=$(ldd "$1" 2>/dev/null)
    for lib in $LINKED_LIBS; do
        line=$(printf '%s\n' "$ldd_out" | grep -F "$lib" | head -n 1)
        case $line in
            '' | *'not found'*) missing="$missing $lib" ;;
        esac
    done
    for lib in $LOADED_LIBS; do
        find_lib "$lib" || missing="$missing $lib"
    done
    [ -z "$missing" ] && return 0
    names=
    for lib in $missing; do names="$names $(pkg_name "$(lib_key "$lib")")"; done
    case $missing in *libvulkan.so.1*) names="$names $(pkg_name vulkan-driver)" ;; esac
    warn "系统缺少 typemark 运行所需的库：$missing"
    warn "安装后再启动（$OS_NAME）：sudo $PM$names"
}

check_glibc() {
    have=$(ldd --version 2>&1 | grep -m 1 -oE '[0-9]+\.[0-9]+')
    [ -n "$have" ] || die "识别不出本机的 glibc 版本（typemark 需要 glibc）"
    [ "$(printf '%s\n%s\n' "$GLIBC_MIN" "$have" | sort -V | head -n 1)" = "$GLIBC_MIN" ] && return 0
    die "本机 glibc 是 $have，这个安装包里的 typemark 需要 glibc >= $GLIBC_MIN。
请换用针对旧 glibc 构建的安装包，或在 $OS_NAME 上从源码构建（见 README）。"
}

# ---------- 解包 ----------
payload() { tail -n +"$ARCHIVE_LINE" "$SELF"; }

extract_payload() {
    TMPDIR_X=$(mktemp -d /tmp/typemark-setup.XXXXXX) || die "无法创建临时目录"
    trap 'rm -rf "$TMPDIR_X"' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    got=$(payload | sha256sum | cut -d' ' -f1)
    [ "$got" = "$ARCHIVE_SHA256" ] || die "安装包校验失败，文件可能没下载完整（期望 $ARCHIVE_SHA256，实际 ${got:-读取失败}）"
    payload | tar -xzf - -C "$TMPDIR_X" || die "解压失败"
}

# ---------- 安装范围 ----------
# root 装到 /usr/local，普通用户装到 ~/.local；桌面入口和图标总是放到桌面环境会扫描的数据目录
resolve_paths() {
    [ -n "$PREFIX" ] || { [ "$MODE" = system ] && PREFIX=/usr/local || PREFIX=$HOME/.local; }
    BINDIR=$PREFIX/bin
    if [ "$MODE" = user ]; then
        DATA_HOME=${XDG_DATA_HOME:-$HOME/.local/share}
    else
        DATA_HOME=$PREFIX/share
    fi
    APPSDIR=$DATA_HOME/applications
    ICONSDIR=$DATA_HOME/icons
    MIMEDIR=$DATA_HOME/mime
    METAINFO_DIR=$DATA_HOME/metainfo
}

# ---------- 安装 ----------
install_files() {
    mkdir -p "$BINDIR" "$APPSDIR" || die "无法创建安装目录（权限不够？）"
    # 先删再写：typemark 正在运行时，直接覆盖旧二进制会报 Text file busy
    rm -f "$BINDIR/typemark"
    cp "$1/typemark" "$BINDIR/typemark" && chmod 755 "$BINDIR/typemark" || die "写入 $BINDIR/typemark 失败"
    # Exec 只有在路径含空格时才加引号：xdg-utils 解析 Exec 时不认引号，会把带引号的条目当成不可用
    awk -v b="$BINDIR/typemark" '
        BEGIN { q = (index(b, " ") ? "\"" : ""); e = "Exec=" q b q " %f" }
        /^#/ {next}
        /^Exec=/{print e; next}
        {print}
    ' "$1/typemark.desktop" > "$APPSDIR/$DESKTOP_ID.typemark.tmp" \
        && mv -f "$APPSDIR/$DESKTOP_ID.typemark.tmp" "$APPSDIR/$DESKTOP_ID" \
        || die "写入 $APPSDIR/$DESKTOP_ID 失败"
    for s in $ICON_SIZES; do
        d=$ICONSDIR/hicolor/${s}x${s}/apps
        mkdir -p "$d" && cp "$1/icons/${s}x${s}/apps/typemark.png" "$d/typemark.png" || warn "写入 $d/typemark.png 失败"
    done
    d=$ICONSDIR/hicolor/scalable/apps
    mkdir -p "$d" && cp "$1/icons/scalable/apps/typemark.svg" "$d/typemark.svg" || warn "写入 $d/typemark.svg 失败"
    # AppStream 元数据：GNOME Software / Discover 这类软件商店的列表页靠它
    if [ -f "$1/typemark.metainfo.xml" ]; then
        mkdir -p "$METAINFO_DIR" && cp "$1/typemark.metainfo.xml" "$METAINFO_DIR/" \
            || warn "写入 $METAINFO_DIR/typemark.metainfo.xml 失败"
    fi
    if [ "$MODE" = system ]; then
        mkdir -p "$PREFIX/share/licenses/typemark" && cp "$1/LICENSE" "$PREFIX/share/licenses/typemark/LICENSE"
    fi
}

# 系统的 MIME 库里没有 Markdown 类型时（老版 shared-mime-info）补一份，否则桌面环境不知道 .md 是什么
register_mime() {
    MIME_INSTALLED=0
    for d in /usr/share/mime /usr/local/share/mime "$HOME/.local/share/mime"; do
        if grep -qs 'type="text/markdown"' "$d"/packages/*.xml 2>/dev/null; then return 0; fi
    done
    mkdir -p "$MIMEDIR/packages" && cp "$1/typemark-markdown.xml" "$MIMEDIR/packages/" || { warn "登记 Markdown MIME 类型失败"; return 0; }
    MIME_INSTALLED=1
}

# 有这些工具就刷新各桌面环境的缓存，没有就跳过（注销重登后同样生效）
refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$APPSDIR" >/dev/null 2>&1
    else
        say "提示：未安装 $(pkg_name desktop-file-utils)，跳过了应用缓存刷新；开始菜单里没出现 typemark 的话，注销重登一次"
    fi
    if [ "$MIME_INSTALLED" = 1 ]; then
        if command -v update-mime-database >/dev/null 2>&1; then
            update-mime-database "$MIMEDIR" >/dev/null 2>&1
        else
            say "提示：未安装 $(pkg_name shared-mime-info)，跳过了 MIME 缓存刷新；注销重登后 .md 文件才会显示为 Markdown 文档"
        fi
    fi
    command -v xdg-icon-resource >/dev/null 2>&1 && xdg-icon-resource forceupdate --theme hicolor >/dev/null 2>&1
    # Fedora / RHEL 开着 SELinux：新文件要按策略打上标签
    if am_root && command -v restorecon >/dev/null 2>&1; then
        restorecon "$BINDIR/typemark" "$APPSDIR/$DESKTOP_ID" "$ICONSDIR"/hicolor/*/apps/typemark.* >/dev/null 2>&1
    fi
}

# ---------- 默认打开程序 ----------
# 配置写在用户自己的 mimeapps.list 里（GNOME / KDE / XFCE 等现代桌面都读它）。
# 用 sudo 装到系统目录时，要写的是发起 sudo 的那个用户的配置，不是 root 的。
resolve_target_user() {
    TARGET_USER= TARGET_HOME= TARGET_UID= TARGET_GID=
    if am_root; then
        invoking=${SUDO_USER:-${DOAS_USER:-}}
        [ -n "$invoking" ] && [ "$invoking" != root ] || return 0
        home=$(getent passwd "$invoking" 2>/dev/null | cut -d: -f6)
        [ -n "$home" ] && [ "$home" != / ] && [ "$home" != /root ] || return 0
        TARGET_USER=$invoking
        TARGET_HOME=$home
        TARGET_UID=$(id -u "$invoking" 2>/dev/null)
        TARGET_GID=$(id -g "$invoking" 2>/dev/null)
    else
        TARGET_USER=$(id -un)
        TARGET_HOME=$HOME
    fi
}

# 在 [Default Applications] 段里设置默认程序：已有的同名条目被替换，其余内容原样保留
upsert_mimeapps() {
    f=$1
    dir=$(dirname "$f")
    dir_created=0
    if [ ! -d "$dir" ]; then mkdir -p "$dir" || die "无法创建 $dir"; dir_created=1; fi
    file_new=0
    if [ ! -e "$f" ]; then : > "$f" || die "无法创建 $f"; file_new=1; fi
    umask 022
    awk -v id="$DESKTOP_ID" -v mimes="$MIME_TYPES" '
        BEGIN { n = split(mimes, m, " ") }
        /^\[/ {
            if (!done && $0 ~ /^\[Default Applications\][ \t]*$/) {
                print
                for (i = 1; i <= n; i++) print m[i] "=" id
                done = 1
                insec = 1
                next
            }
            insec = 0
        }
        insec {
            key = $0
            sub(/[ \t]*=.*/, "", key)
            for (i = 1; i <= n; i++) if (key == m[i]) next
        }
        { print }
        END {
            if (!done) {
                if (NR > 0) print ""
                print "[Default Applications]"
                for (i = 1; i <= n; i++) print m[i] "=" id
            }
        }
    ' "$f" > "$f.typemark.tmp" && mv -f "$f.typemark.tmp" "$f" || { rm -f "$f.typemark.tmp"; die "更新 $f 失败"; }
    [ "$file_new" = 1 ] && chmod 644 "$f"
    if am_root && [ -n "$TARGET_UID" ]; then
        # 以 root 身份写的配置要还给普通用户，否则那个用户自己改不了
        chown "$TARGET_UID:$TARGET_GID" "$f" 2>/dev/null || warn "无法把 $f 的属主设为 $TARGET_USER，请检查其权限"
        [ "$dir_created" = 1 ] && chown -R "$TARGET_UID:$TARGET_GID" "$dir" 2>/dev/null
    fi
}

remove_from_mimeapps() {
    f=$1
    [ -e "$f" ] || return 0
    tmp=$f.typemark.tmp
    awk -v id="$DESKTOP_ID" '
        /^\[/ { insec = ($0 ~ /^\[(Default Applications|Added Associations)\][ \t]*$/) }
        {
            if (insec) {
                key = $0
                sub(/[ \t]*=.*/, "", key)
                val = $0
                sub(/^[^=]*=/, "", val)
                if (key == "text/markdown" || key == "text/x-markdown") {
                    n = split(val, apps, ";")
                    keep = ""
                    for (i = 1; i <= n; i++) if (apps[i] != "" && apps[i] != id) keep = keep apps[i] ";"
                    if (keep != "") print key "=" keep
                    next
                }
            }
            print
        }
    ' "$f" > "$tmp" && mv -f "$tmp" "$f" || { rm -f "$tmp"; warn "清理 $f 中的关联失败"; }
}

set_default_app() {
    if [ -z "$TARGET_HOME" ]; then
        say "没有可配置的普通用户（当前是 root），请以普通用户执行下面的命令把 .md 的默认打开程序设为 typemark："
        say "  xdg-mime default $DESKTOP_ID text/markdown"
        return 0
    fi
    upsert_mimeapps "$TARGET_HOME/.config/mimeapps.list"
    # 老版桌面只认这个位置
    upsert_mimeapps "$TARGET_HOME/.local/share/applications/mimeapps.list"
    # 桌面专属的 <desktop>-mimeapps.list 优先级高于通用文件：它已经存在时必须一并写入，否则会被它盖掉
    if [ -n "$XDG_CURRENT_DESKTOP" ]; then
        d=$(printf '%s' "$XDG_CURRENT_DESKTOP" | cut -d: -f1 | tr '[:upper:]' '[:lower:]')
        f=$TARGET_HOME/.config/$d-mimeapps.list
        [ -f "$f" ] && upsert_mimeapps "$f"
    fi
    # xdg-mime 按桌面环境走各自的写法；以 root 身份跑时没有那个用户的会话环境，只写文件即可
    if ! am_root && command -v xdg-mime >/dev/null 2>&1; then
        for m in $MIME_TYPES; do xdg-mime default "$DESKTOP_ID" "$m" >/dev/null 2>&1; done
    fi
    say "已把 .md / .markdown 的默认打开程序设为 typemark"
}

# ---------- 卸载 ----------
# 只删安装程序放进去的文件，空目录顺手移除；用户配置里属于 typemark 的关联条目一并撤掉
do_uninstall() {
    resolve_paths
    resolve_target_user
    rm -f "$BINDIR/typemark" "$APPSDIR/$DESKTOP_ID"
    rm -f "$PREFIX/share/licenses/typemark/LICENSE"
    rmdir "$PREFIX/share/licenses/typemark" 2>/dev/null
    for s in $ICON_SIZES; do
        rm -f "$ICONSDIR/hicolor/${s}x${s}/apps/typemark.png"
        rmdir "$ICONSDIR/hicolor/${s}x${s}/apps" "$ICONSDIR/hicolor/${s}x${s}" 2>/dev/null
    done
    rm -f "$ICONSDIR/hicolor/scalable/apps/typemark.svg"
    rmdir "$ICONSDIR/hicolor/scalable/apps" "$ICONSDIR/hicolor/scalable" 2>/dev/null
    rm -f "$METAINFO_DIR/typemark.metainfo.xml"
    rmdir "$METAINFO_DIR" 2>/dev/null
    mime_removed=0
    if [ -e "$MIMEDIR/packages/typemark-markdown.xml" ]; then
        rm -f "$MIMEDIR/packages/typemark-markdown.xml" && mime_removed=1
    fi
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPSDIR" >/dev/null 2>&1
    if [ "$mime_removed" = 1 ] && command -v update-mime-database >/dev/null 2>&1; then
        update-mime-database "$MIMEDIR" >/dev/null 2>&1
    fi
    command -v xdg-icon-resource >/dev/null 2>&1 && xdg-icon-resource forceupdate --theme hicolor >/dev/null 2>&1
    if [ -n "$TARGET_HOME" ]; then
        remove_from_mimeapps "$TARGET_HOME/.config/mimeapps.list"
        remove_from_mimeapps "$TARGET_HOME/.local/share/applications/mimeapps.list"
        for f in "$TARGET_HOME"/.config/*-mimeapps.list; do
            [ -f "$f" ] && remove_from_mimeapps "$f"
        done
    fi
    # 以下若只剩下空的关联文件或刷新缓存时生成的文件（说明本来就是本安装程序建的），一并清掉
    legacy=$APPSDIR/mimeapps.list
    if [ -f "$legacy" ] && ! grep -q '=' "$legacy"; then rm -f "$legacy"; fi
    if [ -d "$APPSDIR" ] && [ -z "$(ls -A "$APPSDIR" 2>/dev/null | grep -vxE 'mimeinfo\.cache|intent\.cache')" ]; then
        rm -f "$APPSDIR/mimeinfo.cache" "$APPSDIR/intent.cache"
    fi
    # packages 空了就整个删掉：用户自己的 MIME 定义只放在 packages/ 里，其余（含各类型子目录）
    # 都是 update-mime-database 生成的派生数据。装到 /usr 这类系统前缀时 packages 非空，自然不会碰
    if [ -d "$MIMEDIR" ] && [ -z "$(ls -A "$MIMEDIR/packages" 2>/dev/null)" ]; then
        rm -rf "$MIMEDIR"
    fi
    rmdir "$MIMEDIR/packages" "$MIMEDIR" "$APPSDIR" "$ICONSDIR/hicolor" "$ICONSDIR" \
        "$PREFIX/share/licenses" "$PREFIX/share" "$PREFIX/bin" "$PREFIX" 2>/dev/null
    say "typemark 已卸载（$PREFIX）。"
    [ -z "$TARGET_HOME" ] || say "用户配置文件 ~/.config/typemark 和渲染缓存 ~/.cache/typemark 未删除。"
}

parse_args() {
    MODE= PREFIX= PREFIX_GIVEN=0 ASSOCIATE=1 UNINSTALL=0 MODE_FLAG=0
    while [ $# -gt 0 ]; do
        case $1 in
            --user) MODE=user; MODE_FLAG=1 ;;
            --system) MODE=system; MODE_FLAG=1 ;;
            --prefix) [ $# -ge 2 ] || die "--prefix 需要一个目录参数"; PREFIX=$2; PREFIX_GIVEN=1; shift ;;
            --prefix=*) PREFIX=${1#--prefix=}; PREFIX_GIVEN=1 ;;
            --no-associate) ASSOCIATE=0 ;;
            --uninstall) UNINSTALL=1 ;;
            -h | --help) usage; exit 0 ;;
            --version) say "typemark 安装程序 $VERSION"; exit 0 ;;
            *) die "未知参数：$1（--help 查看用法）" ;;
        esac
        shift
    done
    case $PREFIX in /*) ;; *) [ -z "$PREFIX" ] || PREFIX=$PWD/$PREFIX ;; esac
}

# 选了系统安装（或从系统目录卸载）但不是 root：在终端里就用 sudo 重新运行自己，否则给出做法
ensure_root_or_reexec() {
    [ "$MODE" = system ] || return 0
    am_root && return 0
    if command -v sudo >/dev/null 2>&1 && [ -t 0 ]; then
        say "修改 $PREFIX 需要 root 权限，正在通过 sudo 重新运行……"
        if [ "$MODE_FLAG" = 1 ]; then exec sudo -- sh "$SELF" "$@"; else exec sudo -- sh "$SELF" --system "$@"; fi
    fi
    die "修改 $PREFIX 需要 root：请加 sudo 重新运行，或改用 --user 作用于当前用户目录"
}

choose_mode() {
    say ""
    say "typemark $VERSION 安装程序"
    say ""
    say "  1) 仅当前用户 —— 装到 ~/.local，不需要 root（默认）"
    say "  2) 所有用户   —— 装到 /usr/local，需要 root"
    printf '请选择 [1/2]：'
    IFS= read -r ans
    case $ans in
        2 | 2*) MODE=system ;;
        *) MODE=user ;;
    esac
    say ""
}

main() {
    parse_args "$@"
    detect_distro
    if [ "$UNINSTALL" = 1 ]; then
        [ -n "$MODE" ] || { am_root && MODE=system || MODE=user; }
        resolve_paths
        ensure_root_or_reexec "$@"
        do_uninstall
        return 0
    fi
    if [ -z "$MODE" ]; then
        if am_root; then
            MODE=system
        elif [ -t 0 ]; then
            choose_mode
        else
            MODE=user
        fi
    fi
    resolve_paths
    ensure_root_or_reexec "$@"
    extract_payload
    check_glibc
    check_libs "$TMPDIR_X/typemark"
    install_files "$TMPDIR_X"
    register_mime "$TMPDIR_X"
    refresh_caches
    if [ "$ASSOCIATE" = 1 ]; then resolve_target_user; set_default_app; fi

    say ""
    say "typemark $VERSION 已安装："
    say "  程序：$BINDIR/typemark"
    say "  开始菜单入口：$APPSDIR/$DESKTOP_ID（搜索 typemark）"
    case ":$PATH:" in
        *":$BINDIR:"*) ;;
        *) say "  提示：$BINDIR 不在 PATH 里，终端里直接敲 typemark 会找不到，可加入 PATH 或用完整路径" ;;
    esac
    undo="sh $SELF --uninstall"
    [ "$MODE_FLAG" = 1 ] && undo="$undo --$MODE"
    [ "$PREFIX_GIVEN" = 1 ] && undo="$undo --prefix $PREFIX"
    say "  卸载：$undo"
}

main "$@"
exit $?   # 必须显式退出：否则 shell 会继续把后面的压缩包当脚本解析
