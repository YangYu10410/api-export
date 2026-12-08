//! 选择面板的 OpenAPI / Postman 导出：只写勾选的接口。

use api_export::ApiExport;
use openidea_plugin::Plugin;
use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use serde_json::Value;

const CTL: &str = r#"
package com.web;

import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.PostMapping;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RestController;

@RestController
@RequestMapping("/api")
public class Ctl {
    @GetMapping("/list")
    public String list() { return null; }

    @PostMapping("/save")
    public String save() { return null; }
}
"#;

fn setup() -> (MockHost, ApiExport) {
    let mock = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "storage",
    ]);
    mock.add_file("/project/src/com/web/Ctl.java", CTL);
    mock.open_editor("/project/src/com/web/Ctl.java", "java", CTL, &[]);

    let mut plugin = ApiExport::default();
    plugin
        .run_command("export-selected", &mock.invocation(), None)
        .unwrap();
    (mock, plugin)
}

fn export(plugin: &mut ApiExport, mock: &MockHost, target: &str, picked: &str) {
    let message = format!(r#"{{"action":"export","target":"{target}","picked":{picked}}}"#);
    plugin
        .handle("picker", ViewEvent::Message(message), &mock.invocation())
        .unwrap();
}

fn read(mock: &MockHost, path: &str) -> String {
    mock.invocation()
        .project()
        .unwrap()
        .read_file(path)
        .unwrap()
}

#[test]
fn openapi_json_contains_only_picked_interfaces() {
    let (mock, mut plugin) = setup();
    export(&mut plugin, &mock, "openapi-json", "[0]");

    let value: Value = serde_json::from_str(&read(&mock, "openapi/Ctl.json")).unwrap();
    assert!(value["paths"]["/api/list"].is_object());
    assert!(value["paths"]["/api/save"].is_null());
}

#[test]
fn openapi_yaml_contains_only_picked_interfaces() {
    let (mock, mut plugin) = setup();
    export(&mut plugin, &mock, "openapi-yaml", "[0]");

    let text = read(&mock, "openapi/Ctl.yaml");
    assert!(text.contains("/api/list"));
    assert!(!text.contains("/api/save"));
}

#[test]
fn panel_keeps_the_editor_when_open_after_export_is_off() {
    let (mock, mut plugin) = setup();
    export(&mut plugin, &mock, "openapi-json", "[0]");

    let path = mock.invocation().editor().unwrap().path();
    assert!(path.ends_with("Ctl.java"), "默认不应打开导出文件：{path}");
}

#[test]
fn panel_opens_the_last_file_when_enabled() {
    let (mock, mut plugin) = setup();
    mock.set_setting("panelOpenAfterExport", "true");
    export(&mut plugin, &mock, "openapi-json", "[0]");

    let path = mock.invocation().editor().unwrap().path();
    assert!(
        path.ends_with("openapi/Ctl.json"),
        "应打开最后写入的文件：{path}"
    );
}

#[test]
fn openapi_infers_the_port_from_the_picker_file_module() {
    let mock = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "storage",
    ]);
    mock.add_file(
        "/project/module-a/src/main/resources/application.yml",
        "server:\n  port: 9090\n",
    );
    mock.add_file("/project/module-a/src/com/web/Ctl.java", CTL);
    mock.open_editor("/project/module-a/src/com/web/Ctl.java", "java", CTL, &[]);

    let mut plugin = ApiExport::default();
    plugin
        .run_command("export-selected", &mock.invocation(), None)
        .unwrap();
    export(&mut plugin, &mock, "openapi-json", "[0]");

    let value: Value = serde_json::from_str(&read(&mock, "openapi/Ctl.json")).unwrap();
    assert_eq!(value["servers"][0]["url"], "http://localhost:9090");
}

#[test]
fn postman_contains_only_picked_interfaces() {
    let (mock, mut plugin) = setup();
    export(&mut plugin, &mock, "postman", "[0]");

    let value: Value =
        serde_json::from_str(&read(&mock, "postman/Ctl.postman_collection.json")).unwrap();
    let requests = value["item"][0]["item"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]["request"]["url"]["raw"]
            .as_str()
            .unwrap()
            .contains("/api/list")
    );
}
