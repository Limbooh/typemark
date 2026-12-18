#!/usr/bin/env python3
"""大文档基准:0.94MB / 12,420 块(gen_large.py 生成),各应用跑 3 次取中位数。

    python3 large_bench.py
"""
import os, statistics, time
sys_dir = os.path.dirname(os.path.abspath(__file__))
import sys
sys.path.insert(0, sys_dir)
import bench as b
doc = os.path.join(sys_dir, "large", "large.md")

def once(app):
    launch_time = time.time()
    p, dt = b.launch(app, doc)
    try:
        c0 = b.cpu_seconds(p.pid); t0 = time.time(); quiet = 0; t_ready = None; peak = 0.0
        while time.time() - t0 < 60:
            time.sleep(0.5)
            c1 = b.cpu_seconds(p.pid); t1 = time.time()
            busy = (c1 - c0) / (t1 - t0); c0, t0 = c1, t1
            peak = max(peak, b.pss_mb(p.pid))
            quiet = quiet + 1 if busy < 0.10 else 0
            if quiet >= 6:
                t_ready = t1 - launch_time
                break
        time.sleep(8)
        return {"win": dt, "ready": t_ready, "pss": b.pss_mb(p.pid), "peak": peak}
    finally:
        b.close(p); time.sleep(2)

res = {"typemark": [], "typora": []}
for i in range(3):
    for app in ("typemark", "typora"):
        res[app].append(once(app))
for app, rs in res.items():
    print(app)
    for r in rs:
        print("   窗口出现 %.3fs   CPU 转入空闲 %.2fs   稳定后 PSS %.0fMB   峰值 PSS %.0fMB" % (r["win"], r["ready"], r["pss"], r["peak"]))
    print("   中位数： 窗口出现 %.3fs   CPU 转入空闲 %.2fs   稳定后 PSS %.0fMB" % tuple(statistics.median(r[k] for r in rs) for k in ("win", "ready", "pss")))
