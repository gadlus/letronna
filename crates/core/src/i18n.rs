//! Presentation strings only. Keep commands, settings keys, model IDs and
//! permission decisions in their original form.
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

static CHINESE: AtomicBool = AtomicBool::new(false);
static ZH_CN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/zh-CN.json")).unwrap_or_default()
});

fn simplified(locale: &str) -> bool {
    let locale = locale.split(['.', '@']).next().unwrap_or_default();
    let mut parts = locale.split(['-', '_']);
    if !parts
        .next()
        .is_some_and(|lang| lang.eq_ignore_ascii_case("zh"))
    {
        return false;
    }
    matches!(
        parts.next().unwrap_or("").to_ascii_lowercase().as_str(),
        "" | "cn" | "sg" | "hans"
    )
}

pub fn select(preference: &str) {
    let chinese = match preference {
        "" | "system" => sys_locale::get_locale().is_some_and(|s| simplified(&s)),
        code => simplified(code),
    };
    CHINESE.store(chinese, Ordering::Relaxed);
}

pub fn chinese() -> bool {
    CHINESE.load(Ordering::Relaxed)
}

/// English is both the lookup key and the fallback for incomplete catalogs.
pub fn tr(english: &str) -> &str {
    if chinese()
        && let Some(local) = ZH_CN.get(english)
    {
        return local;
    }
    english
}

/// Only translate the request. Arguments and the caller's name are data.
pub fn approval(who: &str, name: &str, summary: &str) -> String {
    let action = match name {
        "write_file" => tr(" wants to write {}").replace("{}", summary),
        "edit_file" => tr(" wants to edit {}").replace("{}", summary),
        "apply_patch" => tr(" wants to change {}").replace("{}", summary),
        "run_command" => tr(" wants to run a command").to_owned(),
        "browse" | "use_page" => tr(" wants to {}").replace("{}", summary),
        "search_web" => tr(" wants to search the web").to_owned(),
        "memory" => tr(" wants to change what it remembers").to_owned(),
        "send_job" => tr(" wants to type into a running job").to_owned(),
        "wallet_send" => tr(" wants to send money from your wallet").to_owned(),
        "paid_fetch" => tr(" wants to pay for a page from your wallet").to_owned(),
        other => tr(" wants to use {}").replace("{}", other),
    };
    format!("{who}{action}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_matches_script_before_region() {
        for tag in ["zh", "zh_CN.UTF-8", "zh-Hans", "zh-Hans-TW", "ZH-sg"] {
            assert!(simplified(tag), "{tag}");
        }
        for tag in ["zh-Hant-CN", "zh_TW", "zh-HK", "en", "C", "unknown"] {
            assert!(!simplified(tag), "{tag}");
        }
    }

    #[test]
    fn catalog_preserves_substitutions() {
        assert_eq!(ZH_CN["Settings"], "设置");
        for (english, translated) in ZH_CN.iter() {
            assert!(!translated.trim().is_empty(), "{english}");
            assert_eq!(
                english.matches("{}").count(),
                translated.matches("{}").count(),
                "{english}"
            );
        }
    }
}
