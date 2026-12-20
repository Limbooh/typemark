# Mermaid 内置渲染

不需要 Node.js，也不需要 mermaid-cli：流程图、时序图、思维导图等 23 种图都由内置的渲染器画出来，导出时也原样带着。

## 思维导图

```mermaid
mindmap
  root((typemark))
    阅读
      排版
      公式
      图表
    编辑
    导入导出
```

## 提交图

```mermaid
gitGraph
    commit
    commit
    branch feature
    commit
    commit
    checkout main
    commit
    merge feature
```

## 时间线

```mermaid
timeline
    title 版本
    2026-12-16 : 0.1.0 首个版本
    2026-12-18 : 0.1.2 状态栏
    2026-12-19 : 0.1.5 公式与导入导出
```

## 流程图

```mermaid
flowchart TD
    A[Markdown 文档] --> B[解析]
    B --> C[正文排版]
    B --> D[公式排版]
    B --> E[图表渲染]
    C --> F[GPU 绘制]
    D --> F
    E --> F
```

## 时序图

```mermaid
sequenceDiagram
    participant U as 用户
    participant T as typemark
    participant G as GPU
    U->>T: 打开文档
    T->>T: 解析、排版
    T->>G: 提交绘制
    G-->>U: 显示窗口
    U->>T: 点击段落
    T->>G: 局部重绘
```

## ER 图

```mermaid
erDiagram
    AUTHOR ||--o{ BOOK : writes
    BOOK ||--|{ CHAPTER : contains
    AUTHOR {
        string name
    }
    BOOK {
        string title
        int year
    }
```
