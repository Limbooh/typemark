#!/usr/bin/env python3
"""击键到出帧延迟基准:逐键直接走编辑路径(与真实击键的插入同一条处理路径),gpui 剖析器
记每帧"失效→上屏"(dirty→present),取 p50 / p95。

    python3 latency_bench.py [文档] [击键数] [轮数]    # 默认 large/large.md、60 键、3 轮

打字由被测应用自驱动(探针设 TYPEMARK_DEBUG_TYPE=键数):启动 3 秒后先落一次基线 dump,
再按 120ms/键逐键调 edit()→type_text,完事落盘直方图并退出。全程不需要窗口焦点与
编辑模式,桌面抢不走——外部注入(ydotool/cua-driver)在这台多显示器活桌面上焦点不稳,
而且 gpui 里字符插入走 text-input 提交,本来就不进输入延迟统计,所以直接量
编辑处理→上屏:基准要的"击键→出帧"里,输入路由是亚毫秒级的常量。

直方图是累计的:脚本拿打字前的基线 dump 把启动期的帧逐值扣掉,再精确算分位数;
打字期间的空闲重绘(光标闪烁)又小又快,不伤 p95。样本数少于键数的轮次作废重跑;
每轮启动前清掉编辑草稿(上轮草稿会让这轮走恢复分支)。

被测二进制要用探针构建:`cargo build --release --features bench-profiler`
(TYPEMARK_BIN 可覆盖;默认构建没有探针,TYPEMARK_DEBUG_LATENCY 不生效,脚本等落盘超时)。
"""
import json, os, shutil, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench as b

DOC = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "large", "large.md")
KEYS = int(sys.argv[2]) if len(sys.argv) > 2 else 60
RUNS = int(sys.argv[3]) if len(sys.argv) > 3 else 3
TMP = os.path.join("/tmp", "typemark-latency-bench")
CUA = shutil.which("cua-driver") or os.path.expanduser("~/.local/bin/cua-driver")
CUA_SOCKET = os.path.expanduser("~/.cache/cua-driver/cua-driver.sock")
# 启动(5MB 文档可到几十秒)+ 3 秒等待 + 键数×0.12 + 1.5,再放宽到 180 秒
DUMP_TIMEOUT = 180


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
    """窗口搬回屏内并置顶。两个坑都踩过:
    (1) 应用记忆的窗口位置可能在已断开的显示器上——整窗悬在屏幕外时合成器不发帧
        回调,gpui 不上屏,击键→上屏直方图拿不到样本(轮次作废重跑也救不回来);
    (2) 遮挡同理。摆位固定对基准也是好事:每次测的可见内容一致。摆不动就报错退出,
        静默继续只会测出一份全是 0 样本的假数据。"""
    if not cua_ok():
        raise SystemExit("cua-driver daemon 起不来,无法把窗口摆回屏内")
    win = json.loads(subprocess.run([CUA, "call", "get_window_state",
                                     json.dumps({"pid": pid, "include_accessibility_tree": False})],
                                    capture_output=True, text=True, timeout=60).stdout)
    wid = int(win["window_id"])
    bounds = win.get("window_bounds") or {}
    r = subprocess.run([CUA, "call", "set_window_frame",
                        json.dumps({"pid": pid, "window_id": wid, "x": 100, "y": 100,
                                    "width": bounds.get("width", 1180),
                                    "height": bounds.get("height", 808)})],
                       capture_output=True, text=True, timeout=60)
    if r.returncode != 0:
        raise SystemExit("set_window_frame 失败: %s" % (r.stderr or r.stdout).strip()[:200])
    subprocess.run([CUA, "call", "bring_to_front", json.dumps({"pid": pid})],
                   capture_output=True, text=True, timeout=60)


def clear_drafts():
    """上轮的编辑草稿会让这轮启动走恢复分支(弹通知、光标不在开头)。每轮启动前清掉。"""
    state = os.environ.get("XDG_STATE_HOME", os.path.expanduser("~/.local/state"))
    subprocess.run(["rm", "-rf", os.path.join(state, "typemark", "drafts")])


def once(run):
    """跑一轮,返回扣掉基线后的逐值分布。样本明显偏少(键没全派发)就整轮重跑。"""
    os.makedirs(TMP, exist_ok=True)
    dump = os.path.join(TMP, "dump.json")
    for leftover in (dump, dump + ".base"):
        try:
            os.remove(leftover)
        except FileNotFoundError:
            pass
    for attempt in range(3):
        clear_drafts()
        env = dict(os.environ, TYPEMARK_DEBUG_LATENCY=dump, TYPEMARK_DEBUG_TYPE=str(KEYS))
        p = subprocess.Popen([b.TYPEMARK, DOC], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True, env=env)
        try:
            time.sleep(2.0)  # 探针在启动 3 秒后才开始打字;先把窗口摆回屏内再让它跑
            place_window(p.pid)
            wait_for(dump, DUMP_TIMEOUT)
            stats = read_stats(dump)
            base = read_stats(dump + ".base")
            dist = subtracted_distribution(stats, base)
            if sum(dist.values()) >= KEYS:
                return stats, dist
            print("   打字窗口里只有 %d 帧(键没全派发?),本轮作废重跑" % sum(dist.values()))
        finally:
            b.close(p)  # 探针落盘后自己会退;close 兜底
            time.sleep(1)
    raise SystemExit("连续 3 轮样本验证不过,放弃")


def subtracted_distribution(stats, base):
    """最终 dump 的逐值分布减去基线的逐值分布: {纳秒: 个数}。"""
    def as_dict(dump):
        h = (dump.get("dirty_to_present_ms") or {}).get("raw_ns") or []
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


def wait_for(path, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if os.path.exists(path) and os.path.exists(path + ".base"):
            return
        time.sleep(0.5)
    raise TimeoutError("探针 %d 秒内没有落盘 %s(被测二进制带 bench-profiler 构建了吗?)" % (seconds, path))


def read_stats(path):
    with open(path) as f:
        return json.load(f)


res = []
for run in range(1, RUNS + 1):
    stats, dist = once(run)
    res.append(dist)
    print("第 %d 轮: 击键→上屏 p50 %.1f ms  p95 %.1f ms  p99 %.1f ms  样本 %d" %
          (run, quantile(dist, 0.5), quantile(dist, 0.95), quantile(dist, 0.99), sum(dist.values())))

print("中位数: p50 %.1f ms  p95 %.1f ms" %
      (statistics.median(quantile(d, 0.5) for d in res),
       statistics.median(quantile(d, 0.95) for d in res)))
print("文档: %s (%.2f MB)" % (DOC, os.path.getsize(DOC) / 1e6))
