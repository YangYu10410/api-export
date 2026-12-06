//! 公共命令回归：泛型实参必须按调用方作用域解析。
//!
//! reviewer 的场景：Result 在 com.common，com.common 下也有一个 User；
//! Controller 导入的是 com.foo.User。推送 YAPI 时，请求体和响应体都必须
//! 展开 com.foo.User（alpha），不能展开 com.common.User（beta）。

use api_export::{ApiExport, config};
use openidea_plugin::mock::MockHost;
use openidea_plugin::{HttpResponse, Plugin};
use serde_json::Value;

const CTL: &str = r#"
package com.web;

import com.common.Result;
import com.foo.User;
import org.springframework.web.bind.annotation.PostMapping;
import org.springframework.web.bind.annotation.RequestBody;
import org.springframework.web.bind.annotation.RestController;

@RestController
public class Ctl {
    @PostMapping("/save")
    public Result<User> save(@RequestBody Result<User> body) {
        return null;
    }
}
"#;

fn ok(body: &str) -> HttpResponse {
    HttpResponse { status: 200, headers: Vec::new(), body: body.as_bytes().to_vec() }
}

#[test]
fn export_yapi_resolves_generic_arguments_in_the_callers_scope() {
    let mock = MockHost::install().with_capabilities(&[
        "project.read",
        "editor.read",
        "storage",
        "net.http:yapi.local",
    ]);
    mock.add_file("/project/src/com/web/Ctl.java", CTL);
    mock.add_file(
        "/project/src/com/common/Result.java",
        "package com.common; public class Result<T> { private T data; }",
    );
    mock.add_file(
        "/project/src/com/common/User.java",
        "package com.common; public class User { private String beta; }",
    );
    mock.add_file(
        "/project/src/com/foo/User.java",
        "package com.foo; public class User { private String alpha; }",
    );
    mock.open_editor("/project/src/com/web/Ctl.java", "java", CTL, &[]);
    mock.set_setting("yapiServer", "\"http://yapi.local\"");
    config::save_token("token").unwrap();
    mock.on_fetch(|request| {
        if request.url.contains("/api/project/get") {
            Ok(ok(r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[{"_id":7,"name":"Ctl"}]}}"#))
        } else if request.url.contains("/api/interface/save") {
            Ok(ok(r#"{"errcode":0,"errmsg":"成功","data":{"_id":101}}"#))
        } else {
            Ok(ok(r#"{"errcode":0,"errmsg":"成功","data":{}}"#))
        }
    });

    let mut plugin = ApiExport::default();
    let outcome = plugin.run_command("export-yapi", &mock.invocation(), None).unwrap();
    assert!(outcome.unwrap().contains("已推送 1 个接口"), "推送应成功");

    let save = mock
        .requests()
        .into_iter()
        .find(|request| request.url.contains("/api/interface/save"))
        .expect("应调用 interface/save");
    let body: Value = serde_json::from_slice(save.body.as_deref().expect("save 应带 JSON body")).unwrap();

    let request_schema: Value = serde_json::from_str(body["req_body_other"].as_str().unwrap()).unwrap();
    assert_eq!(request_schema["properties"]["data"]["properties"]["alpha"]["type"], "string");
    assert!(request_schema["properties"]["data"]["properties"]["beta"].is_null(), "请求体不能展开 beta");

    let response_schema: Value = serde_json::from_str(body["res_body"].as_str().unwrap()).unwrap();
    assert_eq!(response_schema["properties"]["data"]["properties"]["alpha"]["type"], "string");
    assert!(response_schema["properties"]["data"]["properties"]["beta"].is_null(), "响应体不能展开 beta");
}
