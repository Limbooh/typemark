#!/usr/bin/env bash
# 用 typemark.spec 把免安装包打成 rpm 和 src rpm，输出到 target/release/bundle/。
# src rpm 交给 Copr / OBS 这类云端构建服务，它们按自己的发行版重打。
# 需要 rpmbuild（Arch 上是 rpm-tools 包；Fedora / openSUSE 自带）。
# 用法：packaging/rpm/build-rpm.sh [typemark-v<版本>-linux-x64.tar.gz]
#   不给免安装包时用 target/release/bundle/ 里现成的那份。
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
die() { echo "错误：$*" >&2; exit 1; }

VERSION=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
SPEC_VERSION=$(sed -n 's/^Version:[[:space:]]*//p' "$ROOT/packaging/rpm/typemark.spec" | head -1)
[ "$VERSION" = "$SPEC_VERSION" ] || die "typemark.spec 的 Version 是 $SPEC_VERSION，Cargo.toml 是 $VERSION，先改成一致"

TARBALL=${1:-$ROOT/target/release/bundle/typemark-v$VERSION-linux-x64.tar.gz}
[ -f "$TARBALL" ] || die "找不到免安装包 $TARBALL（先用 packaging/linux/build-installer.sh 打出来）"
command -v rpmbuild >/dev/null 2>&1 || die "缺少 rpmbuild（Arch：pacman -S rpm-tools）"

BUNDLE="$ROOT/target/release/bundle"
TOP="$ROOT/target/release/rpm-top"
rm -rf "$TOP"
mkdir -p "$TOP/SOURCES" "$BUNDLE"
cp "$TARBALL" "$TOP/SOURCES/"

# --nodeps：Arch 的 rpm 数据库里没有系统装的包，构建依赖的检查在这里必然失败；
# 校验工具缺不缺由 spec 的 %check 自己判断
BUILD=(rpmbuild --nodeps --define "_topdir $TOP")
SPEC="$ROOT/packaging/rpm/typemark.spec"
"${BUILD[@]}" -bb "$SPEC" > "$TOP/rpmbuild.log" 2>&1 \
    || { tail -n 20 "$TOP/rpmbuild.log" >&2; die "rpmbuild 失败，完整日志在 $TOP/rpmbuild.log"; }
"${BUILD[@]}" -bs "$SPEC" > "$TOP/rpmbuild-srpm.log" 2>&1 \
    || { tail -n 20 "$TOP/rpmbuild-srpm.log" >&2; die "出 src rpm 失败，完整日志在 $TOP/rpmbuild-srpm.log"; }
cp "$TOP"/RPMS/x86_64/*.rpm "$TOP"/SRPMS/*.src.rpm "$BUNDLE/"

echo
echo "rpm：$BUNDLE/$(basename "$TOP/RPMS/x86_64/"*.rpm)"
echo "src rpm：$BUNDLE/$(basename "$TOP/SRPMS/"*.src.rpm)"
echo "SHA256："
sha256sum "$TOP"/RPMS/x86_64/*.rpm "$TOP"/SRPMS/*.src.rpm | sed "s|$TOP/[^:]*/||"
