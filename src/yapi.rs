//! YAPI 客户端与请求体构造。
//!
//! 只依赖 [`Transport`] trait，不直接调用 `host::fetch`：这样整条链路（URL、请求体、
//! 成功判定、分类缓存）都能在宿主机用假 Transport 单测，不需要 wasm 也不需要 MockHost。

use crate::model::{ApiDoc, Param};
use crate::schema;
use serde_json::{Map, Value, json};

/// 一次 HTTP 请求（与 SDK 的类型解耦，便于测试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Request { method: "GET", url: url.into(), headers: Vec::new(), body: None }
    }

    pub fn post(url: impl Into<String>, body: impl Into<String>) -> Self {
        Request {
            method: "POST",
            url: url.into(),
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: Some(body.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YapiError {
    /// HTTP 状态非 200。
    Http(u16),
    /// 响应不是 JSON。
    NotJson,
    /// YAPI 返回了业务错误（`errcode != 0` / `errmsg`）。
    Api(String),
    /// 网络层失败（连接、超时、DNS…）。
    Net(String),
    /// 缺少网络能力。
    Denied(String),
}

impl std::fmt::Display for YapiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            YapiError::Http(status) => write!(f, "HTTP {status}"),
            YapiError::NotJson => write!(f, "返回不是 JSON"),
            YapiError::Api(message) => write!(f, "{message}"),
            YapiError::Net(message) => write!(f, "{message}"),
            YapiError::Denied(capability) => write!(f, "缺少网络权限 {capability}"),
        }
    }
}

impl std::error::Error for YapiError {}

/// 发请求的能力，由 `lib.rs` 用 `host::fetch` 实现，测试里用假实现。
pub trait Transport {
    fn send(&self, request: &Request) -> Result<Response, YapiError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cat {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Project {
    pub id: String,
    pub cats: Vec<Cat>,
}

pub struct Client<'a> {
    pub server: String,
    pub token: String,
    pub switch_notice: bool,
    pub transport: &'a dyn Transport,
}

impl<'a> Client<'a> {
    pub fn new(server: impl Into<String>, token: impl Into<String>, switch_notice: bool, transport: &'a dyn Transport) -> Self {
        let mut server = server.into();
        while server.ends_with('/') {
            server.pop();
        }
        Client { server, token: token.into(), switch_notice, transport }
    }

    /// `GET /api/project/get`：拿项目 id 与分类列表。
    pub fn project(&self) -> Result<Project, YapiError> {
        let url = format!("{}/api/project/get?token={}", self.server, encode_component(&self.token));
        let value = self.check(self.transport.send(&Request::get(url))?)?;
        let data = value.get("data").cloned().unwrap_or(Value::Null);

        let id = data.get("_id").map(value_to_string).unwrap_or_default();
        let mut cats = parse_cats(&data);

        // YAPI 的 project/get 用 token 认证时，controller 只用 params.id 查分类列表；
        // token 调用没有 params.id，所以 data.cat 会返回空数组。拿到项目 id 后再用
        // id 查一次，才能复用已有分类，避免每次推送都新建同名分类。
        if cats.is_empty() && !id.is_empty() {
            let url = format!(
                "{}/api/project/get?id={}&token={}",
                self.server,
                encode_component(&id),
                encode_component(&self.token)
            );
            let value = self.check(self.transport.send(&Request::get(url))?)?;
            if let Some(data) = value.get("data") {
                cats = parse_cats(data);
            }
        }

        Ok(Project { id, cats })
    }

    /// 找到名为 `name` 的分类；不存在就创建。新建的会追加进 `project.cats`。
    pub fn ensure_cat(&self, project: &mut Project, name: &str, desc: &str) -> Result<String, YapiError> {
        if let Some(cat) = project.cats.iter().find(|cat| cat.name == name) {
            return Ok(cat.id.clone());
        }

        let body = json!({
            "desc": desc,
            "project_id": project.id,
            "name": name,
            "token": self.token,
        })
        .to_string();
        let url = format!("{}/api/interface/add_cat", self.server);
        let value = self.check(self.transport.send(&Request::post(url, body))?)?;
        let id = value.get("data").and_then(|data| data.get("_id")).map(value_to_string).unwrap_or_default();
        project.cats.push(Cat { id: id.clone(), name: name.to_string() });
        Ok(id)
    }

    /// `POST /api/interface/save`，返回 YAPI 的 `_id`（可能为空）。
    pub fn save(&self, catid: &str, doc: &ApiDoc, now: i64) -> Result<String, YapiError> {
        let body = payload(doc, &self.token, catid, self.switch_notice, now).to_string();
        let url = format!("{}/api/interface/save", self.server);
        let value = self.check(self.transport.send(&Request::post(url, body))?)?;
        Ok(saved_id(&value))
    }

    fn check(&self, response: Response) -> Result<Value, YapiError> {
        check_response(response)
    }
}

/// 成功判定见 `docs/SPEC.md` §4.5。
pub fn check_response(response: Response) -> Result<Value, YapiError> {
    if response.status != 200 {
        return Err(YapiError::Http(response.status));
    }
    let value: Value = serde_json::from_str(&response.body).map_err(|_| YapiError::NotJson)?;

    let code = value.get("errcode").or_else(|| value.get("code")).and_then(Value::as_i64);
    let message = value.get("errmsg").or_else(|| value.get("message")).and_then(Value::as_str).unwrap_or("");
    let ok = code == Some(0) || message == "成功" || message == "成功！";
    if !ok {
        let reason = if message.trim().is_empty() { "未知错误".to_string() } else { message.to_string() };
        return Err(YapiError::Api(reason));
    }
    Ok(value)
}

/// 构造 `/api/interface/save` 的请求体（字段表见 `docs/SPEC.md` §4.2）。
pub fn payload(doc: &ApiDoc, token: &str, catid: &str, switch_notice: bool, now: i64) -> Value {
    let mut map = Map::new();

    map.insert("token".into(), json!(token));
    map.insert("catid".into(), json!(catid));
    map.insert("switch_notice".into(), json!(switch_notice));
    map.insert("title".into(), json!(doc.name));
    map.insert("path".into(), json!(doc.path));
    map.insert("method".into(), json!(doc.method.as_str()));
    map.insert("status".into(), json!("done"));
    map.insert("type".into(), json!("static"));
    map.insert("tag".into(), json!([]));
    map.insert("api_opened".into(), json!(false));
    map.insert("index".into(), json!(0));
    map.insert("edit_uid".into(), json!(0));
    map.insert("__v".into(), json!(0));
    map.insert("add_time".into(), json!(now));
    map.insert("up_time".into(), json!(now));
    map.insert("markdown".into(), json!(doc.desc));
    map.insert("desc".into(), json!(html_of(&doc.desc)));
    map.insert("query_path".into(), json!({ "params": [], "path": doc.path }));

    map.insert("req_headers".into(), Value::Array(doc.effective_headers().iter().map(header_json).collect()));
    map.insert("req_query".into(), Value::Array(doc.query.iter().map(query_json).collect()));

    if !doc.path_params.is_empty() {
        map.insert("req_params".into(), Value::Array(doc.path_params.iter().map(path_json).collect()));
    }

    if let Some(body) = &doc.body {
        map.insert("req_body_type".into(), json!("json"));
        map.insert("req_body_form".into(), json!([]));
        map.insert("req_body_is_json_schema".into(), json!(true));
        map.insert("req_body_other".into(), json!(schema::json_schema(body).to_string()));
    } else if !doc.form.is_empty() {
        map.insert("req_body_type".into(), json!("form"));
        map.insert("req_body_is_json_schema".into(), json!(false));
        map.insert("req_body_form".into(), Value::Array(doc.form.iter().map(form_json).collect()));
    }

    map.insert("res_body_type".into(), json!("json"));
    map.insert("res_body_is_json_schema".into(), json!(true));
    match &doc.response {
        Some(response) => {
            map.insert("res_body".into(), json!(schema::json_schema(response).to_string()));
        }
        None => {
            map.insert("res_body".into(), json!(""));
        }
    }

    Value::Object(map)
}

fn header_json(param: &Param) -> Value {
    json!({
        "name": param.name,
        "value": param.value,
        "desc": param.desc,
        "example": param.value,
        "required": if param.required { 1 } else { 0 },
    })
}

fn query_json(param: &Param) -> Value {
    json!({
        "name": param.name,
        "value": param.value,
        "example": param.value,
        "desc": param.desc,
        "required": if param.required { 1 } else { 0 },
    })
}

fn path_json(param: &Param) -> Value {
    json!({ "name": param.name, "example": param.value, "desc": param.desc })
}

fn form_json(param: &Param) -> Value {
    json!({
        "name": param.name,
        "example": param.value,
        "type": if param.is_file { "file" } else { "text" },
        "required": if param.required { 1 } else { 0 },
        "desc": param.desc,
    })
}

/// 极简 markdown → HTML，只处理段落与代码块（YAPI 的 `desc` 字段是 HTML）。
pub fn html_of(markdown: &str) -> String {
    let mut out = String::new();
    let mut paragraph = String::new();
    let mut in_code = false;

    let flush = |out: &mut String, paragraph: &mut String| {
        if !paragraph.trim().is_empty() {
            out.push_str("<p>");
            out.push_str(&escape_html(paragraph.trim()));
            out.push_str("</p>");
        }
        paragraph.clear();
    };

    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            flush(&mut out, &mut paragraph);
            if in_code {
                out.push_str("</code></pre>");
            } else {
                out.push_str("<pre><code>");
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push_str(&escape_html(line));
            out.push('\n');
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut out, &mut paragraph);
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
        }
    }
    flush(&mut out, &mut paragraph);
    if in_code {
        out.push_str("</code></pre>");
    }
    if out.is_empty() { "<p></p>".to_string() } else { out }
}

fn escape_html(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

fn parse_cats(data: &Value) -> Vec<Cat> {
    let mut cats = Vec::new();
    if let Some(list) = data.get("cat").and_then(Value::as_array) {
        for item in list {
            if let Some(name) = item.get("name").and_then(Value::as_str) {
                cats.push(Cat { id: item.get("_id").map(value_to_string).unwrap_or_default(), name: name.to_string() });
            }
        }
    }
    cats
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

fn saved_id(value: &Value) -> String {
    let Some(data) = value.get("data") else { return String::new() };
    match data {
        Value::Array(items) => items.first().and_then(|item| item.get("_id")).map(value_to_string).unwrap_or_default(),
        other => other.get("_id").map(value_to_string).unwrap_or_default(),
    }
}

fn encode_component(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Field, HttpMethod, Kind, Param};
    use std::cell::RefCell;

    /// 按脚本返回响应，并记录发出的请求。
    struct FakeTransport {
        responses: RefCell<Vec<Result<Response, YapiError>>>,
        requests: RefCell<Vec<Request>>,
    }

    impl FakeTransport {
        fn new(responses: Vec<Result<Response, YapiError>>) -> Self {
            FakeTransport { responses: RefCell::new(responses), requests: RefCell::new(Vec::new()) }
        }
    }

    impl Transport for FakeTransport {
        fn send(&self, request: &Request) -> Result<Response, YapiError> {
            self.requests.borrow_mut().push(request.clone());
            let mut responses = self.responses.borrow_mut();
            if responses.is_empty() {
                Ok(Response { status: 200, body: "{\"errcode\":0}".into() })
            } else {
                responses.remove(0)
            }
        }
    }

    fn ok(body: &str) -> Result<Response, YapiError> {
        Ok(Response { status: 200, body: body.to_string() })
    }

    fn doc() -> ApiDoc {
        let mut name = Field::new("name", Kind::String).with_desc("用户名");
        name.required = true;
        ApiDoc {
            controller: "UserController".into(),
            controller_desc: "用户接口".into(),
            name: "创建用户".into(),
            desc: "创建用户\n\n需要登录".into(),
            path: "/api/users".into(),
            method: HttpMethod::Post,
            headers: Vec::new(),
            path_params: vec![Param::new("id").with_desc("用户 id")],
            query: vec![Param::new("verbose").with_value("true")],
            form: Vec::new(),
            body: Some(Field::object("", vec![name])),
            response: Some(Field::object("", vec![Field::new("code", Kind::Int)])),
            ..ApiDoc::default()
        }
    }

    #[test]
    fn projects_parses_id_and_cats() {
        let transport = FakeTransport::new(vec![ok(
            r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[{"_id":7,"name":"用户"}]}}"#,
        )]);
        let client = Client::new("http://yapi.local/", "tok", true, &transport);
        let project = client.project().unwrap();
        assert_eq!(project.id, "42");
        assert_eq!(project.cats, vec![Cat { id: "7".into(), name: "用户".into() }]);
        assert_eq!(transport.requests.borrow()[0].url, "http://yapi.local/api/project/get?token=tok");
    }

    #[test]
    fn refetches_categories_with_project_id_when_token_response_has_no_cat() {
        let transport = FakeTransport::new(vec![
            ok(r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[]}}"#),
            ok(r#"{"errcode":0,"errmsg":"成功","data":{"_id":42,"cat":[{"_id":7,"name":"用户"}]}}"#),
        ]);
        let client = Client::new("http://yapi.local", "a b", true, &transport);
        let project = client.project().unwrap();

        assert_eq!(project.id, "42");
        assert_eq!(project.cats, vec![Cat { id: "7".into(), name: "用户".into() }]);
        let requests = transport.requests.borrow();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].url, "http://yapi.local/api/project/get?id=42&token=a%20b");
    }

    #[test]
    fn ensure_cat_reuses_existing_and_creates_missing() {
        // 只有 add_cat 会发请求：已有分类直接复用，不产生请求。
        let transport = FakeTransport::new(vec![ok(r#"{"errcode":0,"errmsg":"成功","data":{"_id":9}}"#)]);
        let mut project = Project { id: "42".into(), cats: vec![Cat { id: "7".into(), name: "用户".into() }] };
        let client = Client::new("http://yapi.local", "tok", true, &transport);

        assert_eq!(client.ensure_cat(&mut project, "用户", "desc").unwrap(), "7");
        assert!(transport.requests.borrow().is_empty(), "命中已有分类不应发请求");

        assert_eq!(client.ensure_cat(&mut project, "订单", "订单接口").unwrap(), "9");
        let requests = transport.requests.borrow();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].url, "http://yapi.local/api/interface/add_cat");
        let body: Value = serde_json::from_str(requests[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["name"], "订单");
        assert_eq!(body["project_id"], "42");
        assert_eq!(body["token"], "tok");
    }

    #[test]
    fn payload_has_all_required_fields() {
        let value = payload(&doc(), "tok", "7", true, 1_767_000_000);
        assert_eq!(value["token"], "tok");
        assert_eq!(value["catid"], "7");
        assert_eq!(value["title"], "创建用户");
        assert_eq!(value["path"], "/api/users");
        assert_eq!(value["method"], "POST");
        assert_eq!(value["type"], "static");
        assert_eq!(value["switch_notice"], true);
        assert_eq!(value["add_time"], 1_767_000_000);
        assert_eq!(value["query_path"]["path"], "/api/users");
        assert_eq!(value["req_headers"][0]["name"], "Content-Type");
        assert_eq!(value["req_headers"][0]["required"], 0);
        assert_eq!(value["req_query"][0]["name"], "verbose");
        assert_eq!(value["req_query"][0]["required"], 0, "@RequestParam 默认 required=false 时才为 0");
        assert_eq!(value["req_params"][0]["name"], "id");
        assert_eq!(value["req_body_type"], "json");
        assert_eq!(value["req_body_is_json_schema"], true);

        let body: Value = serde_json::from_str(value["req_body_other"].as_str().unwrap()).unwrap();
        assert_eq!(body["type"], "object");
        assert_eq!(body["properties"]["name"]["type"], "string");
        assert_eq!(body["required"], json!(["name"]));

        let response: Value = serde_json::from_str(value["res_body"].as_str().unwrap()).unwrap();
        assert_eq!(response["properties"]["code"]["type"], "integer");
        assert_eq!(value["desc"], "<p>创建用户</p><p>需要登录</p>");
    }

    #[test]
    fn form_and_upload_use_form_body() {
        let mut doc = doc();
        doc.body = None;
        doc.response = None;
        doc.form = vec![Param::new("file").as_required(), Param::new("desc")];
        doc.form[0].is_file = true;
        let value = payload(&doc, "tok", "7", false, 1);
        assert_eq!(value["req_body_type"], "form");
        assert_eq!(value["req_body_form"][0]["type"], "file");
        assert_eq!(value["req_body_form"][0]["required"], 1);
        assert_eq!(value["req_body_form"][1]["type"], "text");
        assert_eq!(value["res_body"], "", "无响应体时是空串");
    }

    #[test]
    fn errors_are_classified() {
        assert_eq!(check_response(Response { status: 500, body: String::new() }), Err(YapiError::Http(500)));
        assert_eq!(check_response(Response { status: 200, body: "not json".into() }), Err(YapiError::NotJson));
        assert_eq!(
            check_response(Response { status: 200, body: r#"{"errcode":40022,"errmsg":"token 无效"}"#.into() }),
            Err(YapiError::Api("token 无效".into()))
        );
        assert!(check_response(Response { status: 200, body: r#"{"errcode":0,"errmsg":"成功"}"#.into() }).is_ok());
        assert!(check_response(Response { status: 200, body: r#"{"message":"成功！"}"#.into() }).is_ok());
    }

    #[test]
    fn save_returns_id_from_object_or_array() {
        let transport = FakeTransport::new(vec![ok(r#"{"errcode":0,"data":{"_id":101}}"#)]);
        let client = Client::new("http://yapi.local", "tok", true, &transport);
        assert_eq!(client.save("7", &doc(), 1).unwrap(), "101");

        let transport = FakeTransport::new(vec![ok(r#"{"errcode":0,"data":[{"_id":202}]}"#)]);
        let client = Client::new("http://yapi.local", "tok", true, &transport);
        assert_eq!(client.save("7", &doc(), 1).unwrap(), "202");
    }

    #[test]
    fn token_is_percent_encoded_in_query() {
        let transport = FakeTransport::new(vec![ok(r#"{"errcode":0,"data":{}}"#)]);
        let client = Client::new("http://yapi.local", "a b&c", true, &transport);
        let _ = client.project();
        assert_eq!(transport.requests.borrow()[0].url, "http://yapi.local/api/project/get?token=a%20b%26c");
    }

    #[test]
    fn html_wraps_paragraphs_and_code() {
        assert_eq!(html_of("a\n\nb"), "<p>a</p><p>b</p>");
        assert_eq!(html_of("```\nx < 1\n```"), "<pre><code>x &lt; 1\n</code></pre>");
        assert_eq!(html_of(""), "<p></p>");
    }
}
