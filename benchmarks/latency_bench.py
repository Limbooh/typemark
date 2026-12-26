#!/usr/bin/env python3
"""击键基准:逐键直接走编辑路径(与真实击键的插入同一条处理路径),报编辑处理耗时、
gpui 剖析器的"失效→上屏"(dirty→present,即绘制→上屏)与主线程每键 CPU。

    python3 latency_bench.py [文档] [击键数] [轮数]    # 默认 large/large.md、60 键、3 轮

打字由被测应用自驱动(探针设 TYPEMARK_DEBUG_TYPE=键数):启动 3 秒后先落一次基线 dump,
再按 120ms/键逐键调 edit()→type_text,完事落盘直方图并退出。全程不需要窗口焦点与
编辑模式,桌面抢不走——外部注入(ydotool/cua-driver)在这台多显示器活桌面上焦点不稳,
而且 gpui 里字符插入走 text-input 提交,本来就不进输入延迟统计,所以直接量
编辑处理→上屏:基准要的"击键→出帧"里,输入路由是亚毫秒级的常量。

直方图是累计的:脚本拿打字前的基线 dump 把启动期的帧逐值扣掉,再精确算分位数;
打字期间的空闲重绘(光标闪烁)又小又快,不伤 p95。样本数少于键数的轮次作废重跑;
每轮启动前清掉编辑草稿(上轮草稿会让这轮走恢复分支)。

默认打在文档开头(最坏位置:编辑点之后的块都要跟着挪)。环境变量 TYPEMARK_DEBUG_CARET=字节偏移
先让探针把光标挪到那里(与键盘导航同一条路,那一行滚进视野)再打,用来量文档中间:

    TYPEMARK_DEBUG_CARET=471817 python3 latency_bench.py large/large.md 60 3

"击键→上屏"是剖析器的 dirty→present:从窗口被标记失效到上屏。窗口是在编辑处理完、通知重绘
时才标记失效的,所以这个数**不含编辑处理**——每键另报编辑处理(edit 调用本身的墙钟时间,
探针计时)和主线程每键的 CPU 时间(/proc/<pid>/schedstat,取"基线落盘前 → 最终落盘前"这一段,
除以键数;键数按探针参数算,不按时长估——周期是"处理完一键再等 120 ms")。一键的真实代价
≈ 编辑处理 + 击键→上屏。CPU 时间把调度等待排除在外,但同样受频率影响(低频下同样的指令要花
更多时间):比较两个版本时,两边要在同一种频率条件下背靠背测——要么都趁机器空闲时交替测,
要么先把频率顶稳(见 README)。

被测二进制要用探针构建:`cargo build --release --features bench-profiler`
(TYPEMARK_BIN 可覆盖;默认构建没有探针,TYPEMARK_DEBUG_LATENCY 不生效,脚本等落盘超时)。

窗口被锁屏、遮挡或合成器不上屏时拿不到帧:设 TYPEMARK_NO_RAISE=1 跳过置顶,把脚本放进
无头合成器里跑(脚本继承调用方的 WAYLAND_DISPLAY)。
"""
import json, os, shutil, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench as b

DOC = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "large", "large.md")
KEYS = int(sys.argv[2]) if len(sys.argv) > 2 else 60
RUNS = int(sys.argv[3]) if len(sys.argv) > 3 else 3
TMP = os.path.join("/tmp", "typemark-latency-bench")
STATE = os.path.join(TMP, "state")    # 被测进程的状态目录:草稿、会话都落在这里,不碰真实的
CUA = shutil.which("cua-driver") or os.path.expanduser("~/.local/bin/cua-driver")
CUA_SOCKET = os.path.expanduser("~/.cache/cua-driver/cua-driver.sock")
# 启动(5MB 文档可到几十秒)+ 3 秒等待 + 键数×0.12 + 1.5,再放宽到 180 秒
DUMP_TIMEOUT = 180
# 置顶要动真实桌面;锁屏时改成在无头合成器里跑,由调用方设这个变量跳过置顶
NO_RAISE = bool(os.environ.get("TYPEMARK_NO_RAISE"))


def cua_ok():
    """cua-driver daemon 没在跑就按标准方式拉起(Wayland 开关必须有,否则看不到原生窗口)。"""
    if os.path.exists(CUA_SOCKET):
        return True
    subprocess.run(["systemd-run", "--user", "--unit=cua-driver-daemon", "--collect",
                    "-E", "CUA_DRIVER_RS_ENABLE_WAYLAND=1", CUA, "serve"], capture_output=True)
    deadline = time.time() + 8
    while time.time() < deadline and not os.path.exists(CUA_SOCKET):
        time.sleep(0.3)
    return os.path.exists(CUA_SOCKET)


def place_window(pid):
    """把被测窗口置顶。两个坑都踩过:
    (1) 应用记忆的窗口位置可能悬在屏幕外(断开过外接显示器)或被遮挡——合成器对
        不上屏的窗口不发帧回调,gpui 不绘制,击键→上屏直方图拿不到样本;
    (2) KWin 没有让外部客户端改他窗几何的协议,set_window_frame 用不了。
    位置靠 kwinrulesrc 里的「typemark 基准临时摆位」规则(placement=Centered,
    窗口落到主屏内);这里只负责置顶。"""
    if not cua_ok():
        raise SystemExit("cua-driver daemon 起不来,无法把窗口置顶")
    subprocess.run([CUA, "call", "bring_to_front", json.dumps({"pid": pid})],
                   capture_output=True, text=True, timeout=60)


def clear_drafts():
    """上一轮的编辑草稿会让这一轮启动就走恢复分支(弹通知、光标不在开头),每轮启动前清掉。
    被测进程的状态目录指到了临时目录(见 once),清的是那里的草稿,不动使用者的。"""
    shutil.rmtree(os.path.join(STATE, "typemark", "drafts"), ignore_errors=True)


def once(run):
    """跑一轮,返回 (击键→上屏的逐值分布, 绘制耗时的逐值分布, 主线程 CPU 每键毫秒, 编辑处理每键毫秒),
    分布都扣掉了基线。样本明显偏少(键没全派发)就整轮重跑。"""
    os.makedirs(TMP, exist_ok=True)
    dump = os.path.join(TMP, "dump.json")
    for leftover in (dump, dump + ".base"):
        try:
            os.remove(leftover)
        except FileNotFoundError:
            pass
    for attempt in range(3):
        clear_drafts()
        os.makedirs(STATE, exist_ok=True)
        env = dict(os.environ, TYPEMARK_DEBUG_LATENCY=dump, TYPEMARK_DEBUG_TYPE=str(KEYS),
                   XDG_STATE_HOME=STATE)
        p = subprocess.Popen([b.TYPEMARK, DOC], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True, env=env)
        try:
            time.sleep(2.0)  # 探针在启动 3 秒后才开始打字;先把窗口摆回屏内再让它跑
            if not NO_RAISE:
                place_window(p.pid)
            cpu_ns = wait_typing(p.pid, dump)
            stats, base = read_stats(dump), read_stats(dump + ".base")
            dist = subtracted_distribution(stats, base)
            if sum(dist.values()) >= KEYS:
                return dist, subtracted_distribution(stats, base, "draw_ms"), cpu_ns / 1e6 / KEYS, stats.get("edit_ns", 0) / 1e6 / KEYS
            print("   打字窗口里只有 %d 帧(键没全派发?),本轮作废重跑" % sum(dist.values()))
        finally:
            b.close(p)  # 探针落盘后自己会退;close 兜底
            time.sleep(1)
    raise SystemExit("连续 3 轮样本验证不过,放弃")


def wait_typing(pid, path):
    """等探针把最终直方图落到 path(基线先落在 path.base),期间每 50ms 读一次主线程的
    schedstat。返回打字窗口里主线程占用的 CPU 纳秒数:从"基线落盘前的最后一次采样"到
    "最终落盘前的最后一次采样"(末尾那次采样可能已经算进退出时的收尾,不用)。"""
    samples = []  # (时刻, 主线程在 CPU 上跑过的纳秒, 基线是否已落盘)
    deadline = time.time() + DUMP_TIMEOUT
    while time.time() < deadline:
        try:
            with open("/proc/%d/schedstat" % pid) as f:
                oncpu = int(f.read().split()[0])
        except OSError:
            if os.path.exists(path):
                break  # 探针落盘后自己退出,进程没了是正常的
            raise
        samples.append((time.time(), oncpu, os.path.exists(path + ".base")))
        if os.path.exists(path) and samples[-1][2]:
            break
        time.sleep(0.05)
    else:
        raise TimeoutError("探针 %d 秒内没有落盘 %s(被测二进制带 bench-profiler 构建了吗?)" % (DUMP_TIMEOUT, path))
    if not samples[-1][2] or len(samples) < 2:
        raise TimeoutError("探针没有落盘基线 %s.base" % path)
    first = next(i for i, x in enumerate(samples) if x[2])
    return samples[-2][1] - samples[max(first - 1, 0)][1]


def subtracted_distribution(stats, base, tag="dirty_to_present_ms"):
    """最终 dump 的逐值分布减去基线的逐值分布: {纳秒: 个数}。"""
    def as_dict(dump):
        h = (dump.get(tag) or {}).get("raw_ns") or []
        return {v: c for v, c in h}
    final, base_d = as_dict(stats), as_dict(base)
    dist = {}
    for v, c in final.items():
        left = c - base_d.get(v, 0)
        if left > 0:
            dist[v] = left
    return dist


def quantile(dist, q):
    """最近秩分位数:按值排序,取累计计数越过 q×总数的最小值。"""
    total = sum(dist.values())
    acc = 0
    for v in sorted(dist):
        acc += dist[v]
        if acc >= q * total:
            return v / 1e6
    return max(dist) / 1e6


def read_stats(path):
    with open(path) as f:
        return json.load(f)


def report(dist):
    """分布 → "p50 / p90 / p95" 三个毫秒数。"""
    return [quantile(dist, q) for q in (0.5, 0.9, 0.95)]


res, draws, cpus, edits = [], [], [], []
for run in range(1, RUNS + 1):
    dist, draw, cpu_ms, edit_ms = once(run)
    res.append(report(dist))
    draws.append(report(draw))
    cpus.append(cpu_ms)
    edits.append(edit_ms)
    print("第 %d 轮: 击键→上屏 p50 %.2f / p90 %.2f / p95 %.2f ms   其中编辑处理 %.2f ms/键、绘制 p50 %.2f ms   主线程 CPU 每键 %.2f ms   样本 %d" %
          (run, *res[-1], edit_ms, draws[-1][0], cpu_ms, sum(dist.values())))


def med(i):
    return statistics.median(r[i] for r in res)


print("中位数: 击键→上屏 p50 %.2f / p90 %.2f / p95 %.2f ms   其中编辑处理 %.2f ms/键、绘制 p50 %.2f ms   主线程 CPU 每键 %.2f ms" %
      (med(0), med(1), med(2), statistics.median(edits), statistics.median(d[0] for d in draws), statistics.median(cpus)))
print("文档: %s (%.2f MB)" % (DOC, os.path.getsize(DOC) / 1e6))
