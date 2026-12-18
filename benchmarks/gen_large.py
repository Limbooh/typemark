#!/usr/bin/env python3
"""生成 0.94MB / 12,420 块的大文档 benchmarks/large/large.md(随机种子固定,可复现)。

    python3 gen_large.py
"""
import os, random

random.seed(20261218)
words = "性能 测试 文档 渲染 排版 编辑 阅读 光标 滚动 表格 列表 代码 引用 标题 段落 内存 启动 窗口".split()
zh = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定之行法民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期根论运农指几九区强放决西被干做必战先回则任取据处队南给色光门即保治北造百规热领七海口东导器压志世金增争济阶油思术极交受联什认六共权收证改清己美再采转更单风切打白教速花带安场身车例真务具万每目至达走积示议声报斗完类八离华名确才科张信马节话米整空元况今集温传土许步群广石记需段研界拉林律叫且究观越织装影算低持音众书布复容儿须际商非验连断深难近矿千周委素技备半办青省列习响约支般史感劳便团往酸历市克何除消构府称太准精值号率族维划选标写存候毛亲快效斯院查江型眼王按格养易置派层片始却专状育厂京识适属圆包火住调满县局照参红细引听该铁价严"

def para(i):
    return "".join(random.choice(zh) for _ in range(30))

blocks = []
i = 0
while len(blocks) < 12420:
    i += 1
    blocks.append("## 第 %d 节：性能测试样例" % i)
    r = i % 9
    if r == 0:
        blocks.append("%s **加粗** 与 `行内代码 %d` 混排，以及[链接](https://example.com/%d)。" % (para(i)[:16], i % 97, i))
    else:
        blocks.append(para(i))
    if i % 4 == 0:
        blocks.append("- 第一项 %s\n- 第二项 %s\n- 第三项 %s" % (para(i)[:8], para(i + 1)[:8], para(i + 2)[:8]))
    if i % 5 == 0:
        blocks.append("> 引用： %s" % para(i + 3)[:20])
    if i % 7 == 0:
        blocks.append("| 列一 | 列二 | 列三 |\n|---|---|---|\n| %d | %s | %s |\n| %s | %d | %s |" % (i, para(i)[:6], para(i)[:6], para(i)[:6], i * 2, para(i)[:6]))
    if i % 10 == 0:
        blocks.append("```rust\nfn item_%d(x: &str) -> usize {\n    x.len() + %d\n}\n```" % (i, i % 13))
blocks = blocks[:12420]
text = "\n\n".join(blocks) + "\n"
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "large")
os.makedirs(out, exist_ok=True)
path = os.path.join(out, "large.md")
open(path, "w", encoding="utf-8").write(text)
print("blocks=%d bytes=%d (%.2f MB) 小节=%d -> %s" % (len(blocks), len(text.encode()), len(text.encode()) / 1e6, i, path))
