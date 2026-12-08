//! 单接口 OpenAPI / Postman：只导出光标所在方法。

use api_export::ApiExport;
use openidea_plugin::Plugin;
use openidea_plugin::mock::MockHost;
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
    public String list() { return "list"; }

    @PostMapping("/save")
    public String save() { return "save"; }
}
"#;

fn setup() -> (MockHost, ApiExport) {
    let mock = MockHost::install().with_capabilities(&[
        "project.read",
        "project.write",
        "editor.read",
        "storage",
        "clipboard",
    ]);
    mock.add_file("/project/src/com/web/Ctl.java", CTL);
    let line = CTL
        .lines()
        .position(|line| line.contains("return \"list\""))
        .expect("测试源码里应有 list 方法") as u32;
    mock.open_editor(
        "/project/src/com/web/Ctl.java",
        "java",
        CTL,
        &[(line, 0, line, 0)],
    );
    (mock, ApiExport::default())
}

fn read(mock: &MockHost, path: &str) -> String {
    mock.invocation()
        .project()
        .unwrap()
        .read_file(path)
        .unwrap()
}

#[test]
fn exports_only_the_method_at_caret_as_openapi_json() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("export-current-openapi", &mock.invocation(), None)
        .unwrap();

    let value: Value = serde_json::from_str(&read(&mock, "openapi/Ctl-list.json")).unwrap();
    assert!(value["paths"]["/api/list"].is_object());
    assert!(value["paths"]["/api/save"].is_null());
}

#[test]
fn exports_only_the_method_at_caret_as_openapi_yaml() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("export-current-openapi-yaml", &mock.invocation(), None)
        .unwrap();

    let text = read(&mock, "openapi/Ctl-list.yaml");
    assert!(text.contains("/api/list"));
    assert!(!text.contains("/api/save"));
}

#[test]
fn exports_only_the_method_at_caret_as_postman() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("export-current-postman", &mock.invocation(), None)
        .unwrap();

    let value: Value =
        serde_json::from_str(&read(&mock, "postman/Ctl-list.postman_collection.json")).unwrap();
    let requests = value["item"][0]["item"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]["request"]["url"]["raw"]
            .as_str()
            .unwrap()
            .contains("/api/list")
    );
}

#[test]
fn copies_only_the_method_at_caret_as_openapi_json() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("copy-current-openapi", &mock.invocation(), None)
        .unwrap();

    let text = mock.clipboard().expect("应写入剪贴板");
    let value: Value = serde_json::from_str(&text).unwrap();
    assert!(value["paths"]["/api/list"].is_object());
    assert!(value["paths"]["/api/save"].is_null());
}

#[test]
fn copies_only_the_method_at_caret_as_openapi_yaml() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("copy-current-openapi-yaml", &mock.invocation(), None)
        .unwrap();

    let text = mock.clipboard().expect("应写入剪贴板");
    assert!(text.contains("/api/list"));
    assert!(!text.contains("/api/save"));
}

#[test]
fn copies_only_the_method_at_caret_as_postman() {
    let (mock, mut plugin) = setup();
    plugin
        .run_command("copy-current-postman", &mock.invocation(), None)
        .unwrap();

    let value: Value = serde_json::from_str(&mock.clipboard().expect("应写入剪贴板")).unwrap();
    let requests = value["item"][0]["item"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]["request"]["url"]["raw"]
            .as_str()
            .unwrap()
            .contains("/api/list")
    );
}
