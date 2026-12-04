//! YAPI 链路：project/get → add_cat（按需）→ interface/save。

mod common;

use std::cell::RefCell;

use api_export::java::TypeIndex;
use api_export::model::ApiDoc;
use api_export::spring::{Spring, SpringOptions};
use api_export::yapi::{Client, Request, Response, Transport, YapiError};

/// 按顺序返回脚本里的响应，其它请求回 200 空成功体。
struct Fake {
    responses: RefCell<Vec<Response>>,
    requests: RefCell<Vec<Request>>,
}

impl Fake {
    fn new(bodies: Vec<&str>) -> Self {
        Fake {
            responses: RefCell::new(
                bodies.into_iter().map(|body| Response { status: 200, body: body.to_string() }).collect(),
            ),
            requests: RefCell::new(Vec::new()),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.requests.borrow().iter().map(|request| request.url.clone()).collect()
    }

    fn bodies(&self) -> Vec<serde_json::Value> {
        self.requests
            .borrow()
            .iter()
            .filter_map(|request| request.body.as_deref())
            .map(|body| serde_json::from_str(body).expect("请求体应是 JSON"))
            .collect()
    }
}

impl Transport for Fake {
    fn send(&self, request: &Request) -> Result<Response, YapiError> {
        self.requests.borrow_mut().push(request.clone());
        let mut responses = self.responses.borrow_mut();
        if responses.is_empty() {
            Ok(Response { status: 200, body: r#"{"errcode":0,"errmsg":"成功"}"#.to_string() })
        } else {
            Ok(responses.remove(0))
        }
    }
}

fn docs() -> Vec<ApiDoc> {
    let index = TypeIndex::build_from_sources(&common::sources());
    let options = SpringOptions::default();
    let spring = Spring::new(&index, &options);
    let class = index.by_fqn("com.acme.user.UserController").expect("controller");
    spring.collect(class)
}

#[test]
fn reuses_existing_category_and_saves_every_endpoint() {
    let fake = Fake::new(vec![r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[{"_id":7,"name":"UserController"}]}}"#]);
    let client = Client::new("http://yapi.local", "token", true, &fake);
    let mut project = client.project().unwrap();
    assert_eq!(project.id, "42");

    let catid = client.ensure_cat(&mut project, "UserController", "用户接口").unwrap();
    assert_eq!(catid, "7");

    let docs = docs();
    for (position, doc) in docs.iter().enumerate() {
        client.save(&catid, doc, 1_767_000_000 + position as i64).unwrap();
    }

    let urls = fake.urls();
    assert_eq!(urls.len(), 1 + docs.len(), "一次 project/get + 每个接口一次 save");
    assert!(urls[0].contains("/api/project/get"));
    assert!(urls.iter().skip(1).all(|url| url.ends_with("/api/interface/save")));
    assert!(!urls.iter().any(|url| url.contains("add_cat")), "分类已存在时不应创建");

    let bodies = fake.bodies();
    assert_eq!(bodies.len(), docs.len());
    assert!(bodies.iter().all(|body| body["catid"] == "7"));
    assert!(bodies.iter().all(|body| body["token"] == "token"));
    assert_eq!(bodies[0]["title"], "创建用户");
}

#[test]
fn creates_the_missing_category_before_saving() {
    let fake = Fake::new(vec![
        r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[]}}"#,
        // token 调 project/get 时 cat 为空，插件会用 id 再查一次。
        r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[]}}"#,
        r#"{"errcode":0,"errmsg":"成功","data":{"_id":99}}"#,
    ]);
    let client = Client::new("http://yapi.local/", "token", false, &fake);
    let mut project = client.project().unwrap();
    let catid = client.ensure_cat(&mut project, "UserController", "用户接口").unwrap();
    assert_eq!(catid, "99");

    let urls = fake.urls();
    assert!(urls[1].contains("/api/project/get?id=42"));
    assert!(urls[2].ends_with("/api/interface/add_cat"));
    let body = &fake.bodies()[0];
    assert_eq!(body["name"], "UserController");
    assert_eq!(body["project_id"], "42");
    assert_eq!(body["desc"], "用户接口");

    // 第二次不会再创建
    let catid = client.ensure_cat(&mut project, "UserController", "用户接口").unwrap();
    assert_eq!(catid, "99");
    assert_eq!(fake.urls().len(), 3);
}

#[test]
fn payload_carries_request_and_response_shapes() {
    let fake = Fake::new(vec![]);
    let client = Client::new("http://yapi.local", "token", true, &fake);
    let docs = docs();
    let create = docs.iter().find(|doc| doc.name == "创建用户").unwrap();
    client.save("7", create, 1).unwrap();

    let body = &fake.bodies()[0];
    assert_eq!(body["method"], "POST");
    assert_eq!(body["path"], "/api/users");
    assert_eq!(body["req_body_type"], "json");

    let request: serde_json::Value = serde_json::from_str(body["req_body_other"].as_str().unwrap()).unwrap();
    assert_eq!(request["properties"]["name"]["description"], "用户名");
    assert_eq!(request["required"], serde_json::json!(["name"]));
    assert_eq!(request["properties"]["role"]["enum"], serde_json::json!(["ADMIN", "MEMBER"]));

    let response: serde_json::Value = serde_json::from_str(body["res_body"].as_str().unwrap()).unwrap();
    assert_eq!(response["properties"]["data"]["type"], "object");
}

#[test]
fn server_errors_surface_as_api_errors() {
    let fake = Fake::new(vec![r#"{"errcode":40022,"errmsg":"token 无效"}"#]);
    let client = Client::new("http://yapi.local", "bad", true, &fake);
    let error = client.project().unwrap_err();
    assert_eq!(error, YapiError::Api("token 无效".to_string()));
}
