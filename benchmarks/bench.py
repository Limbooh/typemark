#!/usr/bin/env python3
"""typemark / Typora 启动、内存、空闲 CPU 基准。

启动 = 进程 spawn 到合成器首次显示窗口(KWin 脚本在 windowActivated / windowAdded 时打印
时间戳,对被测应用零开销)。内存 = 进程树 PSS 合计;空闲 CPU = 窗口静置期间的 CPU 时间
占比(单核 100%)。

用法(先按 README 装好 KWin 观察脚本和 Typora):
    python3 bench.py startup 10 [文档]   # 启动到窗口出现,各测 n 次
    python3 bench.py steady [文档]       # 内存 / 空闲 CPU

路径可用环境变量覆盖:TYPEMARK_BIN(默认仓库 target/release/typemark)、
TYPORA_BIN(默认 ~/tmp/typora-bench/root/usr/share/typora/Typora,解包官方 deb 所得)。
"""
import json, os, re, statistics, subprocess, sys, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
TYPEMARK = os.environ.get(
    "TYPEMARK_BIN", os.path.join(HERE, "..", "target", "release", "typemark"))
TYPORA = os.environ.get(
    "TYPORA_BIN", os.path.expanduser("~/tmp/typora-bench/root/usr/share/typora/Typora"))
DEFAULT_DOC = os.path.join(HERE, "sample", "readme-v0.1.1.md")
APPS = {"typemark": (TYPEMARK, "typemark"), "typora": (TYPORA, "typora")}
CLK_TCK = os.sysconf("SC_CLK_TCK")

def journal_events(t_from):
    out = subprocess.run(["journalctl", "--user", "--since", "@%d" % int(t_from - 1), "--no-pager", "-o", "json",
                          "--grep", "TMBENCH"], capture_output=True, text=True).stdout
    for line in out.splitlines():
        try:
            e = json.loads(line)
        except Exception:
            continue
        m = re.search(r"TMBENCH (\w+) class=(\S+) title=(.*?) t=(\d+)", e.get("MESSAGE", ""))
        if m:
            yield m[2], int(m[4])

def no_instance(cmd0):
    """同一个可执行文件不能已有实例(Typora 是单实例,新进程只会把文件转交给旧进程)。"""
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                if os.readlink("/proc/%s/exe" % d) == cmd0:
                    raise SystemExit("已有实例在运行: pid %s" % d)
            except OSError:
                pass

def tree(sid):
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                if os.getsid(int(d)) == sid:
                    yield int(d)
            except OSError:
                pass

UNREADABLE = []

def pss_mb(sid):
    total = 0
    del UNREADABLE[:]
    for pid in tree(sid):
        try:
            with open("/proc/%d/smaps_rollup" % pid) as f:
                for l in f:
                    if l.startswith("Pss:"):
                        total += int(l.split()[1])
                        break
        except OSError as e:
            UNREADABLE.append((pid, e.errno))
    return total / 1024

def cpu_seconds(sid):
    total = 0
    for pid in tree(sid):
        try:
            s = open("/proc/%d/stat" % pid).read()
            f = s[s.rfind(")") + 2:].split()
            total += (int(f[11]) + int(f[12])) / CLK_TCK
        except OSError:
            pass
    return total

def launch(app, doc):
    cmd, cls = APPS[app]
    no_instance(os.path.abspath(cmd))
    t0 = time.time()
    p = subprocess.Popen([cmd, doc], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    deadline = t0 + 90
    while time.time() < deadline:
        for c, tms in journal_events(t0):
            if c == cls and tms >= t0 * 1000 - 5:
                return p, tms / 1000 - t0
        time.sleep(0.05)
    raise TimeoutError("%s 90 秒内没有出现窗口" % app)

def close(p):
    subprocess.run(["kill", "-TERM", str(p.pid)])
    for _ in range(100):
        if not list(tree(p.pid)):
            return
        time.sleep(0.1)
    for pid in tree(p.pid):
        subprocess.run(["kill", "-KILL", str(pid)])
    time.sleep(0.5)

def settle(p, at_least=4.0, max_wait=60.0):
    """等后台工作结束:CPU 占用连续两秒低于 1%(至少等 at_least 秒)。"""
    t_end = time.time() + max_wait
    last = cpu_seconds(p.pid); last_t = time.time(); quiet = 0
    start = last_t
    while time.time() < t_end:
        time.sleep(1)
        now = cpu_seconds(p.pid); t = time.time()
        busy = (now - last) / (t - last_t)
        last, last_t = now, t
        quiet = quiet + 1 if busy < 0.01 else 0
        if quiet >= 2 and t - start >= at_least:
            return t - start
    return max_wait

def idle_cpu(p, seconds=20):
    c0 = cpu_seconds(p.pid); t0 = time.time()
    time.sleep(seconds)
    return (cpu_seconds(p.pid) - c0) / (time.time() - t0) * 100

def startup_bench(n, doc):
    res = {"typemark": [], "typora": []}
    for app in res:  # 预热一次(读盘、字体缓存),不计入
        p, _ = launch(app, doc); close(p); time.sleep(1)
    for i in range(n):
        for app in ("typemark", "typora") if i % 2 == 0 else ("typora", "typemark"):
            p, dt = launch(app, doc)
            res[app].append(dt)
            close(p); time.sleep(1.5)
    return res

class Peak(threading.Thread):
    """后台每 0.2 秒采一次进程树 PSS,记录峰值。"""
    def __init__(self, sid):
        super().__init__(daemon=True); self.sid = sid; self.peak = 0.0; self.stop = False
    def run(self):
        while not self.stop:
            self.peak = max(self.peak, pss_mb(self.sid)); time.sleep(0.2)

def steady_bench(doc, idle_s=20):
    res = {}
    for app in ("typemark", "typora"):
        p, dt = launch(app, doc)
        pk = Peak(p.pid); pk.start()
        settle_s = settle(p)
        mem = pss_mb(p.pid); procs = len(list(tree(p.pid)))
        cpu = idle_cpu(p, idle_s)
        pk.stop = True; pk.join()
        close(p)
        res[app] = {"startup": dt, "settle": settle_s, "pss": mem, "peak": pk.peak, "procs": procs, "cpu": cpu, "unreadable": len(UNREADABLE)}
        time.sleep(1.5)
    return res

def show(title, res):
    print("\n== %s ==" % title)
    for app, r in res.items():
        if isinstance(r, list):
            r = sorted(r)
            print("%-9s n=%d  中位数 %.3fs  最小 %.3fs  最大 %.3fs  均值 %.3fs" % (
                app, len(r), statistics.median(r), r[0], r[-1], statistics.mean(r)))
        else:
            print("%-9s 启动 %.3fs  静置等待 %.1fs  内存(PSS) %.1fMB  峰值 %.1fMB  进程数 %d  空闲CPU %.2f%%  读不到smaps %d" % (
                app, r["startup"], r["settle"], r["pss"], r["peak"], r["procs"], r["cpu"], r["unreadable"]))

if __name__ == "__main__":
    what = sys.argv[1]
    if what == "startup":
        doc = os.path.abspath(sys.argv[3]) if len(sys.argv) > 3 else DEFAULT_DOC
        show("启动到窗口显示", startup_bench(int(sys.argv[2]), doc))
    elif what == "steady":
        doc = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else DEFAULT_DOC
        show("稳态", steady_bench(doc))
    else:
        raise SystemExit(__doc__)
