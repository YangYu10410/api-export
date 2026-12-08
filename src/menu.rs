//! 编辑器右键菜单的开关。
//!
//! IDE 的菜单贡献是静态的：插件只能给每条菜单写 `when`，再把设置项通过
//! `host::set_context` 写成 `plugin.<id>.<key>` 上下文键，菜单打开时由 IDE
//! 求值决定显隐。

use openidea_plugin::LogLevel;
use openidea_plugin::host;

/// 一条可配置的右键菜单。
pub struct Item {
    /// 设置页里的布尔项。
    pub setting: &'static str,
    /// `when` 里用的上下文键（不含 `plugin.<id>.` 前缀）。
    pub context: &'static str,
    /// 没保存过设置时的默认值。
    pub default: bool,
}

/// 与 `plugin.toml` 的 `editor.context` 条目一一对应。
pub const ITEMS: &[Item] = &[
    Item {
        setting: "menuExportSelected",
        context: "menu-export-selected",
        default: true,
    },
    Item {
        setting: "menuCurrentMarkdown",
        context: "menu-current-markdown",
        default: true,
    },
    Item {
        setting: "menuCurrentYapi",
        context: "menu-current-yapi",
        default: true,
    },
    Item {
        setting: "menuCurrentOpenapiJson",
        context: "menu-current-openapi-json",
        default: true,
    },
    Item {
        setting: "menuCurrentOpenapiYaml",
        context: "menu-current-openapi-yaml",
        default: true,
    },
    Item {
        setting: "menuCurrentPostman",
        context: "menu-current-postman",
        default: true,
    },
    Item {
        setting: "menuCopyCurrentOpenapi",
        context: "menu-copy-current-openapi",
        default: false,
    },
    Item {
        setting: "menuCopyCurrentOpenapiYaml",
        context: "menu-copy-current-openapi-yaml",
        default: false,
    },
    Item {
        setting: "menuCopyCurrentPostman",
        context: "menu-copy-current-postman",
        default: false,
    },
    Item {
        setting: "menuCopyPath",
        context: "menu-copy-path",
        default: true,
    },
    Item {
        setting: "menuCopyUrl",
        context: "menu-copy-url",
        default: true,
    },
    Item {
        setting: "menuCopyCurl",
        context: "menu-copy-curl",
        default: true,
    },
    Item {
        setting: "menuGenerateHttp",
        context: "menu-generate-http",
        default: true,
    },
    Item {
        setting: "menuControllerMarkdown",
        context: "menu-controller-markdown",
        default: false,
    },
    Item {
        setting: "menuControllerYapi",
        context: "menu-controller-yapi",
        default: false,
    },
    Item {
        setting: "menuOpenapiJson",
        context: "menu-openapi-json",
        default: false,
    },
    Item {
        setting: "menuOpenapiYaml",
        context: "menu-openapi-yaml",
        default: false,
    },
    Item {
        setting: "menuPostman",
        context: "menu-postman",
        default: false,
    },
];

/// 把当前设置写进 IDE 上下文。插件启动和设置页 Apply 后各调一次。
pub fn apply() {
    for item in ITEMS {
        let enabled = host::setting_bool(item.setting).unwrap_or(item.default);
        if let Err(error) = host::set_context(item.context, enabled) {
            host::log(
                LogLevel::Warn,
                &format!("设置右键菜单开关失败（{}）：{error}", item.context),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn items_have_unique_keys() {
        let mut settings = HashSet::new();
        let mut contexts = HashSet::new();
        for item in ITEMS {
            assert!(
                settings.insert(item.setting),
                "设置 key 重复：{}",
                item.setting
            );
            assert!(
                contexts.insert(item.context),
                "上下文 key 重复：{}",
                item.context
            );
        }
        assert_eq!(ITEMS.len(), 18);
    }
}
