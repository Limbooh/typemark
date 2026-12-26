#!/usr/bin/env python3
"""内存随文档大小:每档文档启动一次,静置后读 /proc,看常驻内存怎么随源文件大小涨。

    python3 mem_bench.py [文档...]     # 不给参数:仓库 README.md 与 large/ 下的五档样例

每档输出源文件大小、主进程 RSS(系统监视器里显示的常驻内存)、进程树 PSS、进程私有页
(smaps 的 Private_Clean + Private_Dirty)和堆的大小,单位 MB;最后拿最大的一档和最小的一档算
"每 MB 文档多占多少"。读数前静置 7 秒。样例文档用 gen_large.py 生成:

    python3 gen_large.py && python3 gen_large.py 2 && python3 gen_large.py 5 && python3 gen_large.py 10 && python3 gen_large.py 20

两个版本对比要在同一时段交替着跑:共享页按进程数分摊,机器上别的程序开着关着,
PSS 会浮动十几到二十几 MB(RSS 和私有页不受影响)。
"""
import os, re, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench as b

SETTLE = float(os.environ.get("TYPEMARK_MEM_SETTLE", "7"))
STATE = os.path.join("/tmp", "typemark-mem-bench", "state")    # 被测进程的状态目录,不碰真实的
DEFAULTS = [os.path.join(HERE, "..", "README.md")] + [
    os.path.join(HERE, "large", "large%s.md" % suffix) for suffix in ("", "-2mb", "-5mb", "-10mb", "-20mb")]


def private_mb(pid):
    """进程的私有页(smaps 各映射的 Private_Clean + Private_Dirty 之和)与 [heap] 映射的常驻部分,单位 MB。"""
    priv = heap = 0
    name = ""
    with open("/proc/%d/smaps" % pid) as f:
        for line in f:
            if re.match(r"^[0-9a-f]+-[0-9a-f]+ ", line):
                fields = line.split()
                name = fields[5] if len(fields) > 5 else ""
            elif line.startswith(("Private_Clean:", "Private_Dirty:")):
                priv += int(line.split()[1])
            elif name == "[heap]" and line.startswith("Rss:"):
                heap += int(line.split()[1])
    return priv / 1024, heap / 1024


def status_mb(pid, key):
    with open("/proc/%d/status" % pid) as f:
        for line in f:
            if line.startswith(key + ":"):
                return int(line.split()[1]) / 1024
    return 0.0


def measure(doc):
    """启动一次,静置后读数。被测进程的状态目录指到临时目录:上一份编辑草稿会让启动走恢复分支,
    每次启动前清掉的是临时目录里的草稿,不动使用者的。"""
    shutil.rmtree(os.path.join(STATE, "typemark", "drafts"), ignore_errors=True)
    os.makedirs(STATE, exist_ok=True)
    p = subprocess.Popen([b.TYPEMARK, doc], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True, env=dict(os.environ, XDG_STATE_HOME=STATE))
    try:
        time.sleep(SETTLE)
        rss = status_mb(p.pid, "VmRSS")
        pss = b.pss_mb(p.pid)
        priv, heap = private_mb(p.pid)
    finally:
        b.close(p)
        time.sleep(1)
    return {"doc": doc, "size": os.path.getsize(doc), "rss": rss, "pss": pss, "priv": priv, "heap": heap}


docs = [os.path.abspath(d) for d in sys.argv[1:]] or DEFAULTS
rows = []
for doc in docs:
    if not os.path.exists(doc):
        raise SystemExit("样例文档不存在,先按本文件开头的命令生成: %s" % doc)
    rows.append(measure(doc))

print("%-14s %8s %9s %9s %9s %9s" % ("文档", "源文件", "RSS", "PSS", "私有页", "堆"))
for r in rows:
    print("%-14s %6.2fMB %7.1fMB %7.1fMB %7.1fMB %7.1fMB" % (
        os.path.basename(r["doc"]), r["size"] / 1e6, r["rss"], r["pss"], r["priv"], r["heap"]))
lo, hi = min(rows, key=lambda r: r["size"]), max(rows, key=lambda r: r["size"])
span = (hi["size"] - lo["size"]) / 1e6
if span > 0.5:
    print("每 MB 文档: RSS +%.1f MB  私有页 +%.1f MB  堆 +%.1f MB(%s → %s)" % (
        (hi["rss"] - lo["rss"]) / span, (hi["priv"] - lo["priv"]) / span,
        (hi["heap"] - lo["heap"]) / span, os.path.basename(lo["doc"]), os.path.basename(hi["doc"])))
