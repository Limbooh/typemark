# 用 typemark 写笔记

默认就是排好版的纸。**点进段落直接改**，其余内容保持渲染。

## 今日待办

- 给阅读器加上公式排版
- [x] 修好滚动条

## 公式

$$\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$$

## 架构

```mermaid
flowchart LR
    A[Markdown] --> B[typemark]
    B --> C{导出}
    C --> D[PDF]
    C --> E[Word]
    C --> F[HTML]
```
