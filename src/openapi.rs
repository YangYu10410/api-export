//! ApiDoc → OpenAPI 3.0 JSON。
//!
//! 只做契约导出：路径、动词、参数、请求体、响应和 components.schemas。

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::model::{ApiDoc, Field, Kind, Param};
use crate::schema;

/// 把一组 Controller 渲染成 OpenAPI 3.0 文档。
pub fn document(groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> Value {
    let mut tags: Vec<Value> = Vec::new();
    let mut seen_tags: HashSet<String> = HashSet::new();
    let mut paths = Map::new();
    let mut schemas = Map::new();
    let mut used_ids: HashSet<String> = HashSet::new();

    for (controller, desc, docs) in groups {
        if seen_tags.insert(controller.clone()) {
            let mut tag = Map::new();
            tag.insert("name".to_string(), json!(controller));
            if !desc.trim().is_empty() {
                tag.insert("description".to_string(), json!(desc.trim()));
            }
            tags.push(Value::Object(tag));
        }

        for doc in docs {
            let method = doc.method.as_str().to_ascii_lowercase();
            let operation = operation(doc, controller, config, &mut used_ids, &mut schemas);
            let entry = paths.entry(doc.path.clone()).or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(entry) = entry {
                entry.entry(method).or_insert(operation);
            }
        }
    }

    let mut root = Map::new();
    root.insert("openapi".to_string(), json!("3.0.3"));
    let mut info = Map::new();
    info.insert("title".to_string(), json!(config.api_title));
    info.insert("version".to_string(), json!(config.api_version));
    root.insert("info".to_string(), Value::Object(info));

    if let Some(server) = server_url(config) {
        root.insert("servers".to_string(), json!([{ "url": server }]));
    }
    if !tags.is_empty() {
        root.insert("tags".to_string(), Value::Array(tags));
    }
    root.insert("paths".to_string(), Value::Object(paths));
    if !schemas.is_empty() {
        root.insert("components".to_string(), json!({ "schemas": schemas }));
    }
    Value::Object(root)
}

pub fn to_json_pretty(groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> String {
    serde_json::to_string_pretty(&document(groups, config)).unwrap_or_else(|_| "{}".to_string())
}

pub fn to_yaml(groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> String {
    yaml_serde::to_string(&document(groups, config)).unwrap_or_default()
}

fn operation(
    doc: &ApiDoc,
    controller: &str,
    _config: &Config,
    used_ids: &mut HashSet<String>,
    schemas: &mut Map<String, Value>,
) -> Value {
    let mut op = Map::new();
    op.insert("tags".to_string(), json!([controller]));

    if !doc.name.trim().is_empty() {
        op.insert("summary".to_string(), json!(doc.name.trim()));
    }
    if !doc.desc.trim().is_empty() {
        op.insert("description".to_string(), json!(doc.desc.trim()));
    }
    op.insert("operationId".to_string(), json!(operation_id(doc, controller, used_ids)));

    let mut parameters = Vec::new();
    for param in &doc.headers {
        parameters.push(parameter(param, "header"));
    }
    for param in &doc.path_params {
        parameters.push(parameter(param, "path"));
    }
    for param in &doc.query {
        parameters.push(parameter(param, "query"));
    }
    if !parameters.is_empty() {
        op.insert("parameters".to_string(), Value::Array(parameters));
    }

    if let Some(body) = &doc.body {
        let name = schema_name(&op, "Request");
        schemas.insert(name.clone(), field_schema(body));
        op.insert("requestBody".to_string(), request_body(&json!({ "$ref": format!("#/components/schemas/{name}") })));
    } else if !doc.form.is_empty() {
        let name = schema_name(&op, "Request");
        schemas.insert(name.clone(), form_schema(&doc.form));
        let content_type = doc.content_type().unwrap_or("application/x-www-form-urlencoded");
        op.insert("requestBody".to_string(), request_body_with_content_type(
            &json!({ "$ref": format!("#/components/schemas/{name}") }),
            content_type,
        ));
    }

    let mut responses = Map::new();
    let mut ok = Map::new();
    ok.insert("description".to_string(), json!("OK"));
    if let Some(response) = &doc.response {
        let name = schema_name(&op, "Response");
        schemas.insert(name.clone(), field_schema(response));
        ok.insert(
            "content".to_string(),
            json!({ "application/json": { "schema": { "$ref": format!("#/components/schemas/{name}") } } }),
        );
    }
    responses.insert("200".to_string(), Value::Object(ok));
    op.insert("responses".to_string(), Value::Object(responses));

    Value::Object(op)
}

fn schema_name(op: &Map<String, Value>, suffix: &str) -> String {
    let id = op.get("operationId").and_then(Value::as_str).unwrap_or("endpoint");
    format!("{id}_{suffix}")
}

fn operation_id(doc: &ApiDoc, controller: &str, used: &mut HashSet<String>) -> String {
    let mut name = sanitize(&doc.name);
    if name == "endpoint" {
        name = sanitize(doc.path.trim_matches('/'));
    }
    let base = format!(
        "{}_{}_{}",
        sanitize(controller),
        name,
        doc.method.as_str().to_ascii_lowercase()
    );
    let mut id = base.clone();
    let mut n = 2;
    while used.contains(&id) {
        id = format!("{base}_{n}");
        n += 1;
    }
    used.insert(id.clone());
    id
}

fn sanitize(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    if out.is_empty() { "endpoint".to_string() } else { out }
}

fn parameter(param: &Param, location: &str) -> Value {
    let mut map = Map::new();
    map.insert("name".to_string(), json!(param.name));
    map.insert("in".to_string(), json!(location));
    map.insert("required".to_string(), json!(param.required || location == "path"));
    map.insert("schema".to_string(), param_schema(param));
    if !param.desc.trim().is_empty() {
        map.insert("description".to_string(), json!(param.desc.trim()));
    }
    Value::Object(map)
}

fn param_schema(param: &Param) -> Value {
    let mut schema = kind_schema(&param.kind);
    if param.is_file {
        schema = json!({ "type": "string", "format": "binary" });
    }
    if !param.value.trim().is_empty() {
        if let Value::Object(ref mut map) = schema {
            map.insert("example".to_string(), json!(param.value));
        }
    }
    schema
}

fn kind_schema(kind: &Kind) -> Value {
    match kind {
        Kind::Int => json!({ "type": "integer", "format": "int32" }),
        Kind::Long => json!({ "type": "integer", "format": "int64" }),
        Kind::Number => json!({ "type": "number" }),
        Kind::Boolean => json!({ "type": "boolean" }),
        Kind::Array(inner) => json!({ "type": "array", "items": kind_schema(inner) }),
        Kind::Map => json!({ "type": "object" }),
        Kind::Object | Kind::Unknown => json!({ "type": "object" }),
        Kind::String => json!({ "type": "string" }),
    }
}

fn field_schema(field: &Field) -> Value {
    let mut schema = schema::json_schema(field);
    if let Value::Object(ref mut map) = schema {
        map.remove("$schema");
    }
    schema
}

fn form_schema(params: &[Param]) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in params {
        properties.insert(param.name.clone(), param_schema(param));
        if param.required {
            required.push(json!(param.name));
        }
    }
    let mut map = Map::new();
    map.insert("type".to_string(), json!("object"));
    map.insert("properties".to_string(), Value::Object(properties));
    if !required.is_empty() {
        map.insert("required".to_string(), Value::Array(required));
    }
    Value::Object(map)
}

fn request_body(schema: &Value) -> Value {
    request_body_with_content_type(schema, "application/json")
}

fn request_body_with_content_type(schema: &Value, content_type: &str) -> Value {
    json!({
        "required": true,
        "content": { content_type: { "schema": schema } }
    })
}

fn server_url(config: &Config) -> Option<String> {
    let base = config.server_base_url.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let context = config.context_path.trim_end_matches('/');
    Some(format!("{base}{context}"))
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
            response: Some(Field::object(
                "",
                vec![
                    Field::new("id", Kind::Long),
                    Field::new("name", Kind::String),
                ],
            )),
            ..ApiDoc::default()
        }
    }

    #[test]
    fn writes_paths_parameters_and_schemas() {
        let groups = vec![(
            "UserController".to_string(),
            "用户接口".to_string(),
            vec![doc()],
        )];
        let value = document(&groups, &Config::default());
        assert_eq!(value["openapi"], "3.0.3");
        assert_eq!(value["paths"]["/users/{id}"]["get"]["operationId"], "UserController_users_id_get");
        assert_eq!(value["paths"]["/users/{id}"]["get"]["parameters"][0]["name"], "id");
        assert_eq!(value["paths"]["/users/{id}"]["get"]["parameters"][0]["schema"]["format"], "int64");
        assert_eq!(
            value["paths"]["/users/{id}"]["get"]["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/UserController_users_id_get_Response"
        );
        assert_eq!(
            value["components"]["schemas"]["UserController_users_id_get_Response"]["properties"]["name"]["type"],
            "string"
        );
        assert!(value["components"]["schemas"]["UserController_users_id_get_Response"]["$schema"].is_null());
    }

    #[test]
    fn yaml_round_trips_to_the_same_document() {
        let groups = vec![("UserController".to_string(), "用户接口".to_string(), vec![doc()])];
        let yaml = to_yaml(&groups, &Config::default());
        let back: Value = yaml_serde::from_str(&yaml).expect("valid yaml");
        assert_eq!(back, document(&groups, &Config::default()));
    }

    #[test]
    fn uses_configured_server() {
        let config = Config {
            server_base_url: "http://localhost:8080/".to_string(),
            context_path: "/api".to_string(),
            ..Config::default()
        };
        let value = document(&[("Ctl".to_string(), String::new(), Vec::new())], &config);
        assert_eq!(value["servers"][0]["url"], "http://localhost:8080/api");
    }
}
