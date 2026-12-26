#!/usr/bin/env bash
# 用 typemark.spec 把免安装包打成 rpm，输出到 target/release/bundle/。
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

rpmbuild -bb --define "_topdir $TOP" "$ROOT/packaging/rpm/typemark.spec" > "$TOP/rpmbuild.log" 2>&1 \
    || { tail -n 20 "$TOP/rpmbuild.log" >&2; die "rpmbuild 失败，完整日志在 $TOP/rpmbuild.log"; }
for rpm in "$TOP"/RPMS/x86_64/*.rpm; do
    cp "$rpm" "$BUNDLE/"
done

echo
echo "rpm：$BUNDLE/$(basename "$TOP/RPMS/x86_64/"*.rpm)"
echo "SHA256："
sha256sum "$TOP"/RPMS/x86_64/*.rpm | sed "s|$TOP/RPMS/x86_64/||"
