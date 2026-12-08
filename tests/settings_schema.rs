//! 设置页拆分后的 schema 校验。
//!
//! 这里只做纯 JSON / 清单校验：IDE 侧的 Settings 渲染不在 cargo test 里。

use std::collections::HashSet;

use serde_json::Value;

fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).expect("settings schema 必须是合法 JSON")
}

#[test]
fn settings_pages_have_disjoint_keys() {
    let pages = [
        (
            "general",
            parse(include_str!("../settings/general.schema.json")),
        ),
        (
            "export",
            parse(include_str!("../settings/export.schema.json")),
        ),
        (
            "context-menu",
            parse(include_str!("../settings/context-menu.schema.json")),
        ),
        (
            "type-shapes",
            parse(include_str!("../settings/type-shapes.schema.json")),
        ),
        ("yapi", parse(include_str!("../settings/yapi.schema.json"))),
        (
            "markdown",
            parse(include_str!("../settings/markdown.schema.json")),
        ),
    ];

    let mut seen = HashSet::new();
    for (page, schema) in pages {
        let properties = schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{page} 缺少 properties"));
        for (key, spec) in properties {
            assert!(seen.insert(key.clone()), "设置 key 重复：{key}（{page}）");
            assert!(spec.get("title").is_some(), "{page}.{key} 缺少 title");
        }
    }

    let mut expected: HashSet<String> = [
        "controllerAnnotations",
        "maxDepth",
        "typeShapes",
        "yapiServer",
        "yapiSwitchNotice",
        "markdownDir",
        "markdownOpenAfterExport",
        "serverBaseUrl",
        "contextPath",
        "apiTitle",
        "apiVersion",
        "openapiDir",
        "postmanDir",
        "httpDir",
        "panelOpenAfterExport",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    expected.extend(
        api_export::menu::ITEMS
            .iter()
            .map(|item| item.setting.to_string()),
    );
    assert_eq!(seen, expected);
}

#[test]
fn plugin_manifest_points_at_split_schemas() {
    let manifest = include_str!("../plugin.toml");
    for path in [
        "settings/general.schema.json",
        "settings/export.schema.json",
        "settings/context-menu.schema.json",
        "settings/type-shapes.schema.json",
        "settings/yapi.schema.json",
        "settings/markdown.schema.json",
    ] {
        assert!(manifest.contains(path), "plugin.toml 缺少 {path}");
    }
    assert!(
        !manifest.contains("settings.schema.json"),
        "旧的 settings.schema.json 引用还在"
    );
}

#[test]
fn plugin_manifest_requests_capabilities_for_caret_commands() {
    let manifest = include_str!("../plugin.toml");
    let required = manifest
        .lines()
        .find(|line| line.trim_start().starts_with("required ="))
        .expect("plugin.toml 缺少 [capabilities] required");
    // 右键命令靠 TextEditor::selections() 定位光标；没声明 editor.read 时 IDE 会拒绝，
    // 表现为菜单能点但没有任何反应。
    assert!(
        required.contains("\"editor.read\""),
        "required 缺少 editor.read"
    );
    assert!(
        required.contains("\"clipboard\""),
        "required 缺少 clipboard"
    );
    // settings-changed 事件用来即时刷新右键菜单。
    assert!(required.contains("\"events\""), "required 缺少 events");
}

#[test]
fn editor_context_entries_match_the_menu_settings() {
    let manifest = include_str!("../plugin.toml");
    let schema = parse(include_str!("../settings/context-menu.schema.json"));
    let properties = schema["properties"]
        .as_object()
        .expect("context-menu 缺少 properties");

    let mut whens = Vec::new();
    for block in manifest.split("[[contributes.menus]]").skip(1) {
        let block = block.split("[[contributes").next().unwrap_or(block);
        if !block.contains("menu = \"editor.context\"") {
            continue;
        }
        let when = block
            .lines()
            .find_map(|line| line.trim().strip_prefix("when = "))
            .unwrap_or_else(|| panic!("editor.context 菜单缺少 when：\n{block}"));
        let when = when.trim_matches('"');
        assert!(
            when.contains("editorLangId == 'java'"),
            "editor.context 菜单必须只在 Java 文件显示：{when}"
        );
        whens.push(when.to_string());
    }

    assert_eq!(
        whens.len(),
        api_export::menu::ITEMS.len(),
        "editor.context 条目数应与菜单设置一致"
    );
    for item in api_export::menu::ITEMS {
        let full = format!("plugin.yangyu.api-export.{}", item.context);
        assert!(
            whens
                .iter()
                .any(|when| when.split_whitespace().next() == Some(full.as_str())),
            "plugin.toml 缺少 {full}"
        );
        assert!(
            properties.contains_key(item.setting),
            "context-menu schema 缺少 {}",
            item.setting
        );
    }
}
