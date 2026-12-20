//! 界面语言的英文路径。语言是进程级的全局值，所以这些检查都放在一个测试里，不并发改它。

use std::process::Command;

use typemark::i18n::Locale;
use typemark::{i18n, tr};

/// 用环境变量里的语言跑一次命令行，带上空的配置目录（不读真实配置）。返回标准输出。
fn help_in(locale: &str, config_dir: &std::path::Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_typemark"))
        .arg("--help")
        .env("LC_ALL", locale)
        .env("LANGUAGE", locale)
        .env("XDG_CONFIG_HOME", config_dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn english_switches_text_formats_in_order_and_falls_back() {
    let config_dir = std::env::temp_dir().join(format!("typemark-i18n-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&config_dir);

    // 跟随系统：命令行的帮助按环境变量里的语言来
    let english = help_in("en_US.UTF-8", &config_dir);
    assert!(english.contains("Usage:") && !english.contains("用法："), "{english}");
    let chinese = help_in("zh_CN.UTF-8", &config_dir);
    assert!(chinese.contains("用法：") && !chinese.contains("Usage:"), "{chinese}");

    i18n::set(Locale::En);
    assert_eq!(i18n::current(), Locale::En);
    assert_eq!(tr!("复制"), "Copy");
    assert_eq!(tr!("未知的选项：{}", "x"), "Unknown option: x");
    assert_eq!(tr!("--{} 要在 {} 到 {} 之间：{}", "n", 1, 5, "9"), "--n must be between 1 and 5: 9");
    // 没有译文的句子照中文原样用，不会丢
    assert_eq!(tr!("这一句 deliberately 没有译文"), "这一句 deliberately 没有译文");
    assert_eq!(i18n::lookup("复制"), Some("Copy"));
    assert_eq!(i18n::format("{0} and {1}, again {0}", &[&"a", &"b"]), "a and b, again a");

    i18n::set(Locale::ZhCn);
    assert_eq!(tr!("复制"), "复制");
    assert_eq!(tr!("未知的选项：{}", "x"), "未知的选项：x");
    assert_eq!(i18n::lookup("复制"), None, "中文界面下不去查表");

    std::fs::remove_dir_all(&config_dir).ok();
}
