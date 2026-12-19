//! 起子进程的统一入口。
//!
//! Linux 上本进程在初始化图形栈之前改过 `__EGL_VENDOR_LIBRARY_FILENAMES`，让 glvnd 一个 EGL 厂商库都
//! 不加载（见 `vulkan`）。这个取值只对本进程有意义：原样传给浏览器、对话框程序、剪贴板工具的话，
//! 它们的 OpenGL 初始化会失败。所以子进程的环境里要把本进程写的那一个值摘掉，用户自己设的值不动。

/// glvnd 找 EGL 厂商库用的清单变量；指向一个不存在的文件就等于一个厂商库都不加载。
pub const EGL_VENDORS_VAR: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";
/// 本进程写进上面那个变量的取值："一个 EGL 厂商库都不加载"。
pub const NO_EGL_VENDORS: &str = "/dev/null/typemark-no-egl-vendors.json";

/// 起子进程用的 Command：本进程改写过 EGL 厂商清单变量时，从子进程的环境里把它摘掉。
pub fn command(program: &str) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    if skips_gl(std::env::var_os(EGL_VENDORS_VAR).as_deref()) {
        command.env_remove(EGL_VENDORS_VAR);
    }
    command
}

/// 这个取值是不是本进程写进去的"一个 EGL 厂商库都不加载"。
fn skips_gl(value: Option<&std::ffi::OsStr>) -> bool {
    value == Some(std::ffi::OsStr::new(NO_EGL_VENDORS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_commands_drop_only_our_egl_vendor_override() {
        assert!(skips_gl(Some(std::ffi::OsStr::new(NO_EGL_VENDORS))), "本进程写的那一个值要摘掉");
        assert!(!skips_gl(None), "没设就不用管");
        let user_value = std::ffi::OsStr::new("/usr/share/glvnd/egl_vendor.d/50_mesa.json");
        assert!(!skips_gl(Some(user_value)), "用户自己设的值留给子进程");
        let removed: Vec<_> = command("true")
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        let ours = std::env::var_os(EGL_VENDORS_VAR).is_some_and(|value| skips_gl(Some(&value)));
        assert_eq!(removed.iter().any(|key| key == EGL_VENDORS_VAR), ours, "只有本进程改写过才摘");
    }
}
