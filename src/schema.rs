//! 字段树 → 三种呈现：Markdown 表格行、示例 JSON、JSON Schema。
//!
//! 三条输出要遵守同一套"缩进/示例值"约定，规则见 `docs/SPEC.md` §3.2、§4.3。

use serde_json::{Map, Value, json};

use crate::model::{Field, Kind};

/// 每层嵌套的前缀（easy-yapi 的写法）。
pub const INDENT: &str = "&ensp;&ensp;&#124;─";

/// 顶层字段树 → 表格行 `(带前缀的名字, 类型, 描述)`。
///
/// 顶层若是无名 object（`@RequestBody User body` 建出来的树），直接展开它的字段；
/// 否则（例如 `String` 或 `List<User>`）输出一行本身。
pub fn body_rows(field: &Field) -> Vec<(String, String, String)> {
    let mut rows = Vec::new();
    if field.name.is_empty() {
        // 无名容器（`@RequestBody User` / `@RequestBody List<User>`）：直接展开它承载的字段。
        // 不这么做的话，`List<User>` 会渲染出一行名字为空、类型为 `object[]` 的表行。
        if matches!(field.kind, Kind::Object | Kind::Array(_)) && !field.children.is_empty() {
            for child in &field.children {
                push_rows(child, 0, &mut rows);
            }
            return rows;
        }
        // 无名又列不出字段（标量请求体、推断不出的类型）：不渲染字段表，只留示例 JSON。
        return rows;
    }
    push_rows(field, 0, &mut rows);
    rows
}

fn push_rows(field: &Field, depth: usize, rows: &mut Vec<(String, String, String)>) {
    let name = format!("{}{}", INDENT.repeat(depth), field.name);
    rows.push((name, field.kind.label(), field_desc(field)));
    for child in &field.children {
        push_rows(child, depth + 1, rows);
    }
}

fn field_desc(field: &Field) -> String {
    if field.enum_values.is_empty() {
        return field.desc.clone();
    }
    let values = field.enum_values.join("<br>");
    if field.desc.is_empty() { values } else { format!("{}<br>{}", field.desc, values) }
}

/// 示例 JSON（两空格缩进）。
pub fn demo_json(field: &Field) -> String {
    serde_json::to_string_pretty(&demo_value(field)).unwrap_or_else(|_| "{}".to_string())
}

fn demo_value(field: &Field) -> Value {
    match &field.kind {
        Kind::Array(inner) => Value::Array(vec![demo_element(inner, &field.children)]),
        Kind::Object | Kind::Unknown => demo_object(&field.children),
        other => demo_scalar(other),
    }
}

fn demo_element(inner: &Kind, children: &[Field]) -> Value {
    match inner {
        Kind::Object | Kind::Unknown => demo_object(children),
        other => demo_scalar(other),
    }
}

fn demo_object(children: &[Field]) -> Value {
    let mut map = Map::new();
    for child in children {
        map.insert(child.name.clone(), demo_value(child));
    }
    Value::Object(map)
}

fn demo_scalar(kind: &Kind) -> Value {
    match kind {
        Kind::String => Value::String(String::new()),
        Kind::Int | Kind::Long | Kind::Number => json!(0),
        Kind::Boolean => json!(false),
        Kind::Map => json!({ "": 0 }),
        Kind::Object | Kind::Unknown => Value::Object(Map::new()),
        Kind::Array(_) => Value::Array(Vec::new()),
    }
}

/// 顶层字段树 → JSON Schema（draft-04，带 `$schema`）。
pub fn json_schema(field: &Field) -> Value {
    let mut schema = schema_of(field);
    if let Value::Object(ref mut map) = schema {
        map.insert("$schema".to_string(), json!("http://json-schema.org/draft-04/schema#"));
    }
    schema
}

fn schema_of(field: &Field) -> Value {
    let mut map = Map::new();

    match &field.kind {
        Kind::Array(inner) => {
            map.insert("type".to_string(), json!("array"));
            let element = Field {
                name: String::new(),
                kind: (**inner).clone(),
                children: field.children.clone(),
                // 数组字段上的枚举值其实是元素的枚举值，要带到 items 里。
                enum_values: field.enum_values.clone(),
                ..Field::default()
            };
            map.insert("items".to_string(), schema_of(&element));
        }
        Kind::Map => {
            map.insert("type".to_string(), json!("object"));
        }
        Kind::Object | Kind::Unknown => {
            map.insert("type".to_string(), json!("object"));
            let mut properties = Map::new();
            let mut required = Vec::new();
            for child in &field.children {
                properties.insert(child.name.clone(), schema_of(child));
                if child.required {
                    required.push(Value::String(child.name.clone()));
                }
            }
            map.insert("properties".to_string(), Value::Object(properties));
            if !required.is_empty() {
                map.insert("required".to_string(), Value::Array(required));
            }
        }
        other => {
            map.insert("type".to_string(), json!(other.schema_type()));
        }
    }

    if !field.desc.is_empty() {
        map.insert("description".to_string(), json!(field.desc));
    }
    // 枚举属于元素本身；数组的取值是一个数组，不能把元素枚举放到数组这一层。
    if !field.enum_values.is_empty() && !matches!(field.kind, Kind::Array(_)) {
        map.insert("enum".to_string(), Value::Array(field.enum_values.iter().map(|v| json!(v)).collect()));
    }

    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> Field {
        let mut name = Field::new("name", Kind::String).with_desc("用户名");
        name.required = true;
        Field::object(
            "",
            vec![name, Field::new("age", Kind::Int), Field::new("tags", Kind::Array(Box::new(Kind::String)))],
        )
    }

    #[test]
    fn flattens_nested_rows_with_indent_and_enums() {
        let mut status = Field::new("status", Kind::String).with_enum(vec!["ACTIVE".into(), "INACTIVE".into()]);
        status.desc = "状态".to_string();
        let tree = Field::object("", vec![Field::object("user", vec![Field::new("id", Kind::Long)]), status]);

        let rows = body_rows(&tree);
        assert_eq!(rows[0].0, "user");
        assert_eq!(rows[0].1, "object");
        assert_eq!(rows[1].0, "&ensp;&ensp;&#124;─id");
        assert_eq!(rows[1].1, "long");
        assert_eq!(rows[2].0, "status");
        assert_eq!(rows[2].2, "状态<br>ACTIVE<br>INACTIVE");
    }

    #[test]
    fn demo_uses_empty_strings_and_zeros() {
        let demo: Value = serde_json::from_str(&demo_json(&user())).unwrap();
        assert_eq!(demo["name"], "");
        assert_eq!(demo["age"], 0);
        assert_eq!(demo["tags"], json!([""]));
    }

    #[test]
    fn demo_for_map_and_unknown() {
        let demo: Value = serde_json::from_str(&demo_json(&Field::new("extra", Kind::Map))).unwrap();
        assert_eq!(demo, json!({ "": 0 }));
        let demo: Value = serde_json::from_str(&demo_json(&Field::new("x", Kind::Unknown))).unwrap();
        assert_eq!(demo, json!({}));
        let demo: Value = serde_json::from_str(&demo_json(&Field::new("x", Kind::Boolean))).unwrap();
        assert_eq!(demo, json!(false));
    }

    #[test]
    fn schema_has_types_required_and_enum() {
        let mut status = Field::new("status", Kind::String).with_enum(vec!["A".into(), "B".into()]);
        status.required = true;
        let tree = Field::object("", vec![Field::new("name", Kind::String).with_desc("用户名"), status]);

        let schema = json_schema(&tree);
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-04/schema#");
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["name"]["type"], "string");
        assert_eq!(schema["properties"]["name"]["description"], "用户名");
        assert_eq!(schema["properties"]["status"]["enum"], json!(["A", "B"]));
        assert_eq!(schema["required"], json!(["status"]));
    }

    #[test]
    fn schema_for_array_of_objects() {
        let element = Field::object("", vec![Field::new("id", Kind::Long)]);
        let tree = Field {
            name: String::new(),
            kind: Kind::Array(Box::new(Kind::Object)),
            children: element.children,
            ..Field::default()
        };
        let schema = json_schema(&tree);
        assert_eq!(schema["type"], "array");
        assert_eq!(schema["items"]["properties"]["id"]["type"], "integer");
    }

    #[test]
    fn unnamed_array_body_flattens_to_element_fields() {
        let element = Field::object("", vec![Field::new("id", Kind::Long), Field::new("name", Kind::String)]);
        let body = Field {
            name: String::new(),
            kind: Kind::Array(Box::new(Kind::Object)),
            children: element.children,
            ..Field::default()
        };
        let rows = body_rows(&body);
        assert_eq!(rows.len(), 2, "无名数组请求体应展开元素的字段");
        assert_eq!(rows[0].0, "id");
        assert_eq!(rows[0].1, "long");
    }

    #[test]
    fn unnamed_scalar_body_has_no_field_rows() {
        assert!(body_rows(&Field::new("", Kind::String)).is_empty(), "标量请求体没有字段表");
    }

    #[test]
    fn array_items_carry_the_enum_and_the_array_does_not() {
        let roles = Field::new("roles", Kind::Array(Box::new(Kind::String)))
            .with_enum(vec!["ADMIN".to_string(), "MEMBER".to_string()]);
        let tree = Field::object("", vec![roles]);
        let schema = json_schema(&tree);
        let property = &schema["properties"]["roles"];
        assert_eq!(property["items"]["enum"], json!(["ADMIN", "MEMBER"]));
        assert!(property.get("enum").is_none(), "数组本身不是枚举");
    }
}
