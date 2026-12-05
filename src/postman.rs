//! ApiDoc → Postman Collection v2.1。

use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::model::{ApiDoc, Param};
use crate::schema;

pub fn collection(groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> Value {
    let mut items = Vec::new();
    for (controller, desc, docs) in groups {
        let folder = Map::from_iter([
            ("name".to_string(), json!(controller)),
            ("description".to_string(), json!(desc.trim())),
            ("item".to_string(), Value::Array(docs.iter().map(request).collect())),
        ]);
        items.push(Value::Object(folder));
    }

    let info = json!({
        "name": config.api_title,
        "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
    });
    let variables = json!([
        { "key": "baseUrl", "value": crate::http::server_url(config) },
        { "key": "token", "value": "" }
    ]);

    json!({ "info": info, "item": items, "variable": variables })
}

pub fn to_json_pretty(groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> String {
    serde_json::to_string_pretty(&collection(groups, config)).unwrap_or_else(|_| "{}".to_string())
}

fn request(doc: &ApiDoc) -> Value {
    let name = if doc.name.trim().is_empty() {
        format!("{} {}", doc.method.as_str(), doc.path)
    } else {
        doc.name.trim().to_string()
    };

    let mut request = Map::new();
    request.insert("method".to_string(), json!(doc.method.as_str()));
    request.insert("header".to_string(), Value::Array(headers(doc)));
    request.insert("url".to_string(), url(doc));
    if !doc.desc.trim().is_empty() {
        request.insert("description".to_string(), json!(doc.desc.trim()));
    }
    if let Some(body) = body(doc) {
        request.insert("body".to_string(), body);
    }

    json!({ "name": name, "request": Value::Object(request) })
}

fn headers(doc: &ApiDoc) -> Vec<Value> {
    doc.effective_headers()
        .into_iter()
        .filter(|header| !header.name.trim().is_empty())
        .map(|header| json!({ "key": header.name, "value": header.value, "type": "text" }))
        .collect()
}

fn url(doc: &ApiDoc) -> Value {
    let segments: Vec<String> = doc
        .path
        .trim_start_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(path_segment)
        .collect();
    let raw = if segments.is_empty() {
        "{{baseUrl}}".to_string()
    } else {
        format!("{{{{baseUrl}}}}/{}", segments.join("/"))
    };

    let mut url = Map::new();
    url.insert("raw".to_string(), json!(raw));
    url.insert("host".to_string(), json!(["{{baseUrl}}"]));
    url.insert("path".to_string(), json!(segments));
    if !doc.query.is_empty() {
        url.insert("query".to_string(), Value::Array(doc.query.iter().map(query_param).collect()));
    }
    if !doc.path_params.is_empty() {
        url.insert("variable".to_string(), Value::Array(doc.path_params.iter().map(path_variable).collect()));
    }
    Value::Object(url)
}

fn path_segment(segment: &str) -> String {
    if let Some(inner) = segment.strip_prefix('{').and_then(|value| value.strip_suffix('}')) {
        let name = inner.split(':').next().unwrap_or(inner).trim_start_matches('*');
        if !name.is_empty() {
            return format!(":{name}");
        }
    }
    segment.to_string()
}

fn query_param(param: &Param) -> Value {
    json!({
        "key": param.name,
        "value": param.value,
        "description": param.desc,
        "disabled": false
    })
}

fn path_variable(param: &Param) -> Value {
    json!({
        "key": param.name,
        "value": param.value,
        "description": param.desc
    })
}

fn body(doc: &ApiDoc) -> Option<Value> {
    if let Some(body) = &doc.body {
        return Some(json!({
            "mode": "raw",
            "raw": schema::demo_json(body),
            "options": { "raw": { "language": "json" } }
        }));
    }
    if doc.form.is_empty() {
        return None;
    }
    if doc.is_multipart() {
        let formdata: Vec<Value> = doc
            .form
            .iter()
            .map(|param| {
                if param.is_file {
                    json!({ "key": param.name, "type": "file", "src": [] })
                } else {
                    json!({ "key": param.name, "value": param.value, "type": "text" })
                }
            })
            .collect();
        return Some(json!({ "mode": "formdata", "formdata": formdata }));
    }
    let urlencoded: Vec<Value> = doc
        .form
        .iter()
        .map(|param| json!({ "key": param.name, "value": param.value, "type": "text" }))
        .collect();
    Some(json!({ "mode": "urlencoded", "urlencoded": urlencoded }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Field, HttpMethod, Kind, Param};

    fn doc() -> ApiDoc {
        ApiDoc {
            controller: "UserController".to_string(),
            controller_desc: "用户接口".to_string(),
            name: "查询用户".to_string(),
            desc: "按 id 查询".to_string(),
            path: "/users/{id}".to_string(),
            method: HttpMethod::Get,
            path_params: vec![Param {
                name: "id".to_string(),
                required: true,
                kind: Kind::Long,
                ..Param::default()
            }],
            query: vec![Param {
                name: "verbose".to_string(),
                required: false,
                kind: Kind::Boolean,
                ..Param::default()
            }],
            ..ApiDoc::default()
        }
    }

    #[test]
    fn builds_collection_request() {
        let groups = vec![("UserController".to_string(), "用户接口".to_string(), vec![doc()])];
        let value = collection(&groups, &Config::default());
        assert_eq!(value["info"]["schema"], "https://schema.getpostman.com/json/collection/v2.1.0/collection.json");
        assert_eq!(value["item"][0]["name"], "UserController");
        assert_eq!(value["item"][0]["item"][0]["request"]["method"], "GET");
        assert_eq!(value["item"][0]["item"][0]["request"]["url"]["raw"], "{{baseUrl}}/users/:id");
        assert_eq!(value["item"][0]["item"][0]["request"]["url"]["variable"][0]["key"], "id");
        assert_eq!(value["item"][0]["item"][0]["request"]["url"]["query"][0]["key"], "verbose");
    }

    #[test]
    fn renders_json_body() {
        let mut value = doc();
        value.method = HttpMethod::Post;
        value.body = Some(Field::object("", vec![Field::new("name", Kind::String)]));
        let groups = vec![("Ctl".to_string(), String::new(), vec![value])];
        let value = collection(&groups, &Config::default());
        assert_eq!(value["item"][0]["item"][0]["request"]["body"]["mode"], "raw");
        assert!(value["item"][0]["item"][0]["request"]["body"]["raw"].as_str().unwrap().contains("\"name\""));
    }
}
