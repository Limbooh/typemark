//! 附件、主题、显卡驱动筛选、配置、ZIP、剪贴板的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    // attachments.rs
    ("文件名不是合法的 UTF-8", "File name is not valid UTF-8"),
    ("不是支持的图片格式", "Not a supported image format"),
    // theme.rs
    ("浅色", "Light"),
    ("深色", "Dark"),
    // vulkan.rs
    (
        "typemark: 本机没有可用的 NVIDIA 设备，已跳过它的 {} 驱动初始化（vulkan_icd = \"all\" 可关闭）",
        "typemark: no usable NVIDIA device on this machine; skipped initializing its {} driver (set vulkan_icd = \"all\" to turn this off)",
    ),
    (
        "typemark: 有可用的 Vulkan 显卡，跳过 OpenGL 驱动初始化（设 TYPEMARK_ALLOW_GL=1 可保留）",
        "typemark: a usable Vulkan GPU is present; skipping OpenGL driver initialization (set TYPEMARK_ALLOW_GL=1 to keep it)",
    ),
    // zip.rs
    ("不是 ZIP 文件（找不到中央目录）", "Not a ZIP file (central directory not found)"),
    ("ZIP 的中央目录损坏", "The ZIP central directory is corrupt"),
    ("ZIP 条目加了密，读不了", "Encrypted ZIP entries cannot be read"),
    ("ZIP 的文件头损坏", "The ZIP local file header is corrupt"),
    ("ZIP 的条目数据不完整", "ZIP entry data is incomplete"),
    ("ZIP 条目解压失败：{}", "Failed to decompress ZIP entry: {}"),
    ("ZIP 条目用了不支持的压缩方式（{}）", "ZIP entry uses an unsupported compression method ({})"),
    // clipboard.rs
    ("启动 PowerShell 失败：{}", "Failed to start PowerShell: {}"),
    ("PowerShell 写剪贴板失败", "PowerShell failed to write to the clipboard"),
    ("系统里没有 {}，装上它才能往剪贴板里放公式", "{} is not installed; install it to put formulas on the clipboard"),
    ("启动 {} 失败：{}", "Failed to start {}: {}"),
    ("{} 没有正常结束：{}", "{} did not exit normally: {}"),
    ("{} 写剪贴板失败", "{} failed to write to the clipboard"),
    ("{} 转不出 Markdown", "{} does not convert to Markdown"),
];
