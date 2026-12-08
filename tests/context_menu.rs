//! 右键菜单开关：activate / settings-changed 后写入 IDE 上下文。

use api_export::{ApiExport, menu};
use openidea_plugin::mock::MockHost;
use openidea_plugin::{ContextValue, Event, Plugin};

#[test]
fn activate_applies_defaults_and_saved_settings() {
    let mock = MockHost::install().with_capabilities(&["project.read", "events"]);
    mock.set_setting("menuCopyPath", "false");

    let mut plugin = ApiExport::default();
    plugin.activate(&mock.context("yangyu.api-export")).unwrap();

    let keys = mock.context_keys();
    for item in menu::ITEMS {
        let expected = if item.setting == "menuCopyPath" {
            false
        } else {
            item.default
        };
        assert_eq!(
            keys.get(item.context),
            Some(&ContextValue::Flag(expected)),
            "上下文键 {} 的值不对",
            item.context
        );
    }
}

#[test]
fn settings_changed_event_reapplies_menu_context() {
    let mock = MockHost::install().with_capabilities(&["project.read", "events"]);
    let mut plugin = ApiExport::default();
    plugin.activate(&mock.context("yangyu.api-export")).unwrap();
    assert_eq!(
        mock.context_keys().get("menu-openapi-json"),
        Some(&ContextValue::Flag(false))
    );

    mock.set_setting("menuOpenapiJson", "true");
    plugin.handle_events(
        &[Event::Other {
            kind: "settings-changed".into(),
            data: "[\"menuOpenapiJson\"]".into(),
        }],
        &mock.invocation(),
    );

    assert_eq!(
        mock.context_keys().get("menu-openapi-json"),
        Some(&ContextValue::Flag(true))
    );
}

#[test]
fn activation_survives_missing_events_capability() {
    let mock = MockHost::install().with_capabilities(&["project.read"]);
    let mut plugin = ApiExport::default();
    plugin.activate(&mock.context("yangyu.api-export")).unwrap();
    assert_eq!(
        mock.context_keys().get("menu-export-selected"),
        Some(&ContextValue::Flag(true))
    );
}
