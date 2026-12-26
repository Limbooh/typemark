//! 崩溃恢复的存储：未保存修改的草稿与会话（上次打开的文件），都在 XDG 状态目录里。
//!
//! 草稿按文档路径的哈希命名，编辑时节流写盘（约两秒一次），kill -9 也不丢超过两秒的输入；
//! 保存成功、用户放弃修改或切走文档时清理。路径没有的文档（内置示例上写的东西）
//! 共用一个 `untitled` 槽位。会话只记一个上次打开的文件路径，启动没带参数就接着打开它。
//! 状态目录不进配置文件：这是恢复数据，不是用户设置。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const STATE_DIR_NAME: &str = "typemark";
const DRAFTS_DIR: &str = "drafts";
const UNTITLED: &str = "untitled";
const SESSION_FILE: &str = "session.json";

/// 会话文件：目前只有上次打开的文档。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
struct Session {
    /// 上次打开的文档路径；内置示例不记。
    last_file: Option<String>,
}

thread_local! {
    /// 状态目录的线程级覆盖：测试往临时目录里写,不碰真实的用户状态。
    static STATE_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 把状态目录指到别的目录（测试用）。传 `None` 恢复默认位置。
#[doc(hidden)]
pub fn override_state_dir(dir: Option<PathBuf>) {
    STATE_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = dir);
}

/// 状态目录：`$XDG_STATE_HOME/typemark`，没有时 `~/.local/state/typemark`。
pub fn state_dir() -> PathBuf {
    if let Some(dir) = STATE_DIR_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return dir;
    }
    let root = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config::home_dir().join(".local").join("state"));
    root.join(STATE_DIR_NAME)
}

/// 路径的稳定哈希（FNV-1a）：草稿文件名按它来，跨版本不变（std 的 DefaultHasher 不保证）。
fn path_hash(path: &Path) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// 一篇文档的草稿文件：按规范路径的哈希命名；没有路径的（内置示例）共用 `untitled`。
fn draft_file(file: Option<&Path>) -> PathBuf {
    let name = file.map_or_else(|| UNTITLED.to_string(), |path| {
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        format!("{}-{}", path_hash(&canonical), canonical.extension().and_then(|ext| ext.to_str()).unwrap_or("md"))
    });
    state_dir().join(DRAFTS_DIR).join(name)
}

/// 把文档当前文本写成草稿（目录顺带建好）。先写临时文件再改名：写到一半被打断（退出、
/// 被杀）也不会留下半截草稿。写失败静默：恢复是尽力而为的事。
pub fn write_draft(file: Option<&Path>, text: &str) {
    let path = draft_file(file);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut tmp = path.clone().into_os_string();
    tmp.push(".tmp");
    if std::fs::write(&tmp, text.as_bytes()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// 读文档的草稿；没有或读不出来返回 None。
pub fn read_draft(file: Option<&Path>) -> Option<String> {
    std::fs::read_to_string(draft_file(file)).ok().filter(|text| !text.is_empty())
}

/// 草稿和磁盘上的文档是否不同（不同才值得恢复）。
pub fn draft_differs(file: &Path) -> bool {
    match (std::fs::read(file), read_draft(Some(file))) {
        (Ok(bytes), Some(draft)) => String::from_utf8_lossy(&bytes) != draft,
        (Err(_), Some(_)) => true,
        _ => false,
    }
}

/// 删掉文档的草稿（保存成功或用户放弃修改后）。
pub fn remove_draft(file: Option<&Path>) {
    let _ = std::fs::remove_file(draft_file(file));
}

/// 上次打开的文档（会话文件里的）；没有或读坏了返回 None。
pub fn last_file() -> Option<PathBuf> {
    let text = std::fs::read_to_string(state_dir().join(SESSION_FILE)).ok()?;
    let session: Session = serde_json::from_str(&text).ok()?;
    session.last_file.map(PathBuf::from).filter(|path| path.is_file())
}

/// 记下（或清掉）上次打开的文档。写失败静默。路径转成绝对路径再记：
/// 下次启动的工作目录不一定一样，相对路径会找不到。
pub fn set_last_file(file: Option<&Path>) {
    let last = file.and_then(|path| path.canonicalize().ok().or_else(|| file.map(Path::to_path_buf)));
    let session = Session { last_file: last.map(|path| path.to_string_lossy().into_owned()) };
    if let Ok(text) = serde_json::to_string(&session) {
        let path = state_dir().join(SESSION_FILE);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("typemark-session-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        override_state_dir(Some(dir.clone()));
        dir
    }

    #[test]
    fn drafts_round_trip_per_document_and_for_untitled() {
        let dir = scratch("draft");
        let doc = dir.join("doc").join("笔记.md");
        std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
        std::fs::write(&doc, "磁盘上的内容").unwrap();
        // 写草稿、读回、和磁盘比对
        write_draft(Some(&doc), "改到一半的\n内容");
        assert_eq!(read_draft(Some(&doc)).as_deref(), Some("改到一半的\n内容"));
        assert!(draft_differs(&doc));
        std::fs::write(&doc, "改到一半的\n内容").unwrap();
        assert!(!draft_differs(&doc), "存过盘之后草稿就一样了");
        // 不同文档的草稿互不串
        let other = dir.join("doc").join("别的.md");
        std::fs::write(&other, "").unwrap();
        write_draft(Some(&other), "别的文档的草稿");
        assert_eq!(read_draft(Some(&doc)).as_deref(), Some("改到一半的\n内容"));
        // 没有路径的文档共用一个槽位
        write_draft(None, "示例上写的");
        assert_eq!(read_draft(None).as_deref(), Some("示例上写的"));
        assert_ne!(draft_file(Some(&doc)), draft_file(None));
        // 清理
        remove_draft(Some(&doc));
        assert!(read_draft(Some(&doc)).is_none());
        remove_draft(None);
        remove_draft(Some(&other));
        assert_eq!(read_draft(Some(&other)), None);
        override_state_dir(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_drafts_are_not_restored() {
        let dir = scratch("empty");
        write_draft(None, "");
        assert_eq!(read_draft(None), None, "空草稿不算有东西可恢复");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn session_remembers_the_last_file_and_fresh_paths() {
        let dir = scratch("session");
        let doc = dir.join("文档.md");
        std::fs::write(&doc, "# 好").unwrap();
        assert_eq!(last_file(), None);
        set_last_file(Some(&doc));
        assert_eq!(last_file(), Some(doc.clone()));
        // 文件没了就不恢复(打不开的路径没有意义)
        set_last_file(Some(&dir.join("没有.md")));
        assert_eq!(last_file(), None);
        // 内置示例把会话清掉? 不清:换回示例不该抹掉"上次打开的文档"
        set_last_file(Some(&doc));
        set_last_file(None);
        assert_eq!(last_file(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn draft_names_are_stable_and_distinct() {
        let a = draft_file(Some(Path::new("/tmp/a.md")));
        let b = draft_file(Some(Path::new("/tmp/b.md")));
        assert_ne!(a, b);
        assert_eq!(a, draft_file(Some(Path::new("/tmp/a.md"))), "同名路径两次算出的文件名一致");
        assert!(a.file_name().unwrap().to_string_lossy().len() < 80, "文件名太长会顶到文件系统的上限");
    }
}
