# 性能基准:typemark 与 Typora

本目录是 README「性能对比」一节数据的来源:测量脚本、样例文档与重跑方法。
在同一台机器上重跑即可复核或更新数字。

## 测什么

| 项 | 口径 |
|----|------|
| 启动 | 进程 spawn 到合成器首次显示窗口。时间戳来自 KWin 脚本观察者(见下),对被测应用零开销 |
| 内存 | 进程树全部进程的 PSS(按 session 汇总 `/proc/*/smaps_rollup`),稳态值与峰值都记录 |
| 空闲 CPU | 窗口静置期间的 CPU 时间占比(单核 100%) |

## 准备

1. **typemark**:`cargo build --release`(脚本默认用 `../target/release/typemark`,
   可用环境变量 `TYPEMARK_BIN` 覆盖)。
2. **Typora**:取官方 deb 并校验(只解包到 `~/tmp/typora-bench/root`,不做系统安装;
   路径可用环境变量 `TYPORA_BIN` 覆盖):

   ```bash
   proxy_on; curl -L -o typora.deb https://download.typora.io/linux/typora_1.14.9_amd64.deb
   echo "075db5be472077b4c8f898b2995a6d47c2b932482a1536badf417db4bdc51edfef50083a18e2f2b9eda741c90fad2b1796e92f2826ec9ab03d543931916237c4  typora.deb" | sha512sum -c
   mkdir -p ~/tmp/typora-bench/deb ~/tmp/typora-bench/root
   (cd ~/tmp/typora-bench/deb && bsdtar -xf ../typora.deb)
   bsdtar -xf ~/tmp/typora-bench/deb/data.tar.zst -C ~/tmp/typora-bench/root
   ```

3. **KWin 观察脚本**(Plasma 6,Wayland;窗口首次显示时向 journal 打印时间戳,测完卸载):

   ```bash
   id=$(qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$PWD/benchmarks/kwin-observer.js" tmbench)
   qdbus6 org.kde.KWin /Scripting/Script$id org.kde.kwin.Script.run
   # ……测完:
   qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript tmbench
   ```

   脚本输出经 journald 落地,bench.py 用 `journalctl --user --grep TMBENCH` 读回。

## 跑

```bash
cd benchmarks
python3 gen_large.py                     # 生成 large/large.md(0.94MB / 12,420 块,种子固定)
python3 bench.py startup 10              # 启动到窗口出现,各 10 次(样例:sample/readme-v0.1.1.md)
python3 bench.py startup 5 large/large.md
python3 bench.py steady sample/readme-v0.1.1.md   # 内存 / 空闲 CPU
python3 large_bench.py                   # 大文档:窗口出现 / CPU 转入空闲 / PSS
```

样例文档 `sample/readme-v0.1.1.md` 是 v0.1.1 的 README 快照(带截图与 Mermaid 的典型文档),
冻结进仓库让不同时间的测量有共同的基准;图片路径指向仓库的 `docs/screenshots/`。

## 注意

- **不要用 `WAYLAND_DEBUG=1` 测启动**:它给 typemark 增加 ~50ms,数字会虚高。
- Typora 是单实例:重复启动只是把文件转交给旧进程,bench.py 启动前会检查并报错。
- 测内存时机器要空闲;`unreadable` 列出读不到 smaps 的进程数(权限问题),非 0 时数字偏低。
- PSS 里共享页按进程数分摊:同一台机器上别的程序对 Mesa、字体文件的占用变了,typemark 的 PSS 会浮动
  十几到二十几 MB(2026-12-19 同一个二进制隔三小时测到 97 MB 和 123 MB)。比较两个版本时要背靠背
  交替测,不要拿不同时段的数字相减。
- 有硬件 Vulkan 显卡的机器上,typemark 不再初始化 OpenGL 驱动栈(RSS 少约 34 MB,PSS 少 17–24 MB,看 LLVM 被多少别的进程共用;
  2026-12-20 背靠背实测 RSS 107 / 115 MB → 74 / 81 MB)。和旧版本对比时给两边都设 `TYPEMARK_ALLOW_GL=1`,
  或都更新到带这一项的版本,否则差值里混着这项改动。bench.py 记的是 PSS;系统监视器里的 RSS
  不摊派共享页,比 PSS 大十来 MB。
- typemark 空闲 CPU 在文档含动图/图片时与 Typora 的差异最明显(前者 ~0%,后者 ~12–15%,
  因为 Electron 持续合成动画),文档不含图片时两者都接近 0。
- 测空闲 CPU 时屏幕不能锁着:锁屏后窗口不再上屏合成,Typora 也只有 1% 以下(2026-12-19 实测 0.4%–0.6%),
  这一项会和窗口可见时的数字对不上;启动时间和内存不受影响。
- 发布配置按体积优化(`opt-level = "z"`)之后,启动到窗口出现比默认优化设置慢约 50 ms(README 0.18 → 0.23 s)。
