# typemark 的 rpm：把 Release 里的免安装包（typemark-v<版本>-linux-x64.tar.gz，glibc 2.31 产物）
# 装进系统。二进制是预编译的，这里只搬文件；Copr 和 OBS 都用这一份。
# 发新版本时改 Version；同版本的免安装包重打过就升 Release。
# 本机试打（Arch 上装 rpm-tools）：
#   mkdir -p ~/tmp/rpm-top/SOURCES && cp typemark-v<版本>-linux-x64.tar.gz ~/tmp/rpm-top/SOURCES/
#   rpmbuild -bb --nodeps --define '_topdir ~/tmp/rpm-top' packaging/rpm/typemark.spec
%global summary_zh 用 GPU 渲染的 Markdown 阅读器与 Live Preview 编辑器

Name:           typemark
Version:        0.2.1
Release:        1%{?dist}
Summary:        GPU-rendered Markdown reader and Live Preview editor
Summary(zh_CN): %{summary_zh}

License:        MIT
URL:            https://gitee.com/limbooh/typemark
Source0:        %{url}/releases/download/v%{version}/typemark-v%{version}-linux-x64.tar.gz

# %check 里用的校验工具。Copr 这类云端构建环境只装这里声明的包，不写就等于不验
BuildRequires:  desktop-file-utils
BuildRequires:  appstream

# 二进制只动态链接 glibc、libxcb（连带 libXau / libXdmcp）和 libxkbcommon。
# Vulkan 由渲染后端在运行时加载，放进 Recommends：没有显卡驱动的机器也装得上
Requires:       libxcb
Requires:       libxkbcommon
Requires:       libxkbcommon-x11
Recommends:     vulkan-loader
Recommends:     mesa-vulkan-drivers
Suggests:       google-noto-sans-cjk-fonts

# 预编译、已剥离的二进制：依赖手写，不出 debuginfo，不让打包脚本再处理它
AutoReqProv:    no
%global debug_package %{nil}
%global __strip /bin/true
%global _build_id_links none

ExclusiveArch:  x86_64

%description
Typora-style reading with Obsidian-style in-place editing: the interface is drawn on
the GPU by GPUI (Zed's UI framework) with no browser engine. LaTeX formulas are
typeset locally (typst), Mermaid diagrams and code highlighting are pure Rust. From
the command line it converts Markdown to PDF, HTML and Word and back, and it works as
an MCP server for AI assistants.

%description -l zh_CN
Typora 式的阅读排版、Obsidian 式的原地编辑：界面由 GPUI（Zed 的界面框架）画在 GPU 上，
不嵌浏览器内核。LaTeX 公式本地排版（typst），Mermaid 图与代码高亮是纯 Rust 实现。
命令行可以把 Markdown 转成 PDF / HTML / Word，也可以反向导入；内置 MCP 服务器，
AI 助手可以直接调用。

%prep
%setup -q -T -c
tar -xzf %{SOURCE0}

%build
# 预编译的二进制，没有要构建的东西

%install
install -Dm755 typemark %{buildroot}%{_bindir}/typemark
install -Dm644 LICENSE %{buildroot}%{_datadir}/licenses/%{name}/LICENSE
# 仓库里的 desktop 文件是模板（Exec 按 /usr/local 写的），这里装在 /usr/bin
install -d %{buildroot}%{_datadir}/applications
sed 's|^Exec=.*|Exec=%{_bindir}/typemark %%f|' docs/typemark.desktop \
    > %{buildroot}%{_datadir}/applications/%{name}.desktop
install -Dm644 typemark-markdown.xml %{buildroot}%{_datadir}/mime/packages/%{name}-markdown.xml
install -Dm644 typemark.metainfo.xml %{buildroot}%{_datadir}/metainfo/%{name}.metainfo.xml
install -d %{buildroot}%{_datadir}/icons/hicolor
cp -r icons/hicolor/. %{buildroot}%{_datadir}/icons/hicolor/

%check
# 有校验工具的构建环境（Copr、OBS）顺手验一下，没有就跳过。
# desktop 文件有问题直接失败；AppStream 只把报告打进日志：组件 ID 目前还是不带域名的 typemark，
# 新版 appstreamcli 对这一点报警告，各发行版带的版本又不一，不让它卡住构建
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate %{buildroot}%{_datadir}/applications/%{name}.desktop
fi
if command -v appstreamcli >/dev/null; then
    appstreamcli validate --no-net --override=cid-desktopapp-is-not-rdns=info \
        %{buildroot}%{_datadir}/metainfo/%{name}.metainfo.xml \
        || appstreamcli validate --no-net %{buildroot}%{_datadir}/metainfo/%{name}.metainfo.xml || :
fi

%files
%{_datadir}/licenses/%{name}/LICENSE
%{_bindir}/typemark
%{_datadir}/applications/%{name}.desktop
%{_datadir}/mime/packages/%{name}-markdown.xml
%{_datadir}/metainfo/%{name}.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/typemark.png
%{_datadir}/icons/hicolor/scalable/apps/typemark.svg

%changelog
* Sat Dec 26 2026 limbooh <limbooh@noreply.gitee.com> - 0.2.1-1
- 0.2.1
