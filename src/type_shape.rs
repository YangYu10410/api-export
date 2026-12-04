//! 第三方分页容器的约定 JSON 形态。
//!
//! 这些类通常不在项目源码里，字段名按常见序列化形态约定，不是从 JAR 解析。
//! Spring Data 和 MyBatis-Plus 都有 `Page`，用 import/包名区分；没有线索时
//! 保持旧的 `T[]` 行为，避免猜错库。

use std::collections::HashSet;

use serde_json::Value;

use crate::java::parser::ClassInfo;
use crate::model::{Field, Kind, TypeRef};

const SPRING_DATA: &str = "org.springframework.data.domain";
const MYBATIS_BASE: &str = "com.baomidou.mybatisplus";

/// 第三方分页容器在文档里的呈现方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeShape {
    /// Spring Data `Page` / `PageImpl`
    SpringPage,
    /// Spring Data `Slice`
    SpringSlice,
    /// MyBatis-Plus `IPage` / `Page`
    MyBatisPage,
    /// 只输出元素数组（`Window` 或无法区分来源的 `Page`）
    ElementArray,
}

/// 判断一个没有项目源码的类型是否属于已知分页容器。
pub fn detect(ty: &TypeRef, from: &ClassInfo) -> Option<TypeShape> {
    match ty.simple_name() {
        "Page" => {
            let spring = is_from(ty, from, SPRING_DATA);
            let mybatis = is_from(ty, from, MYBATIS_BASE);
            Some(match (spring, mybatis) {
                (true, false) => TypeShape::SpringPage,
                (false, true) => TypeShape::MyBatisPage,
                // 两边都能匹配（异常情况）或完全没有 import 线索：保持旧的 T[]。
                _ => TypeShape::ElementArray,
            })
        }
        "PageImpl" => Some(shape_or_array(ty, from, "PageImpl", TypeShape::SpringPage)),
        "Slice" => Some(shape_or_array(ty, from, "Slice", TypeShape::SpringSlice)),
        "IPage" => Some(shape_or_array(ty, from, "IPage", TypeShape::MyBatisPage)),
        "Window" => Some(TypeShape::ElementArray),
        _ => None,
    }
}

/// 按约定形态构造字段树；`element` 是分页容器的元素类型。
pub fn build(shape: TypeShape, name: &str, element: &Field) -> Field {
    match shape {
        TypeShape::ElementArray => element_array(name, element),
        TypeShape::SpringPage => Field::object(
            name,
            vec![
                element_array("content", element),
                Field::new("totalElements", Kind::Long),
                Field::new("totalPages", Kind::Int),
                Field::new("number", Kind::Int),
                Field::new("size", Kind::Int),
                Field::new("numberOfElements", Kind::Int),
                Field::new("first", Kind::Boolean),
                Field::new("last", Kind::Boolean),
                Field::new("empty", Kind::Boolean),
            ],
        ),
        TypeShape::SpringSlice => Field::object(
            name,
            vec![
                element_array("content", element),
                Field::new("number", Kind::Int),
                Field::new("size", Kind::Int),
                Field::new("numberOfElements", Kind::Int),
                Field::new("first", Kind::Boolean),
                Field::new("last", Kind::Boolean),
                Field::new("hasNext", Kind::Boolean),
                Field::new("hasPrevious", Kind::Boolean),
            ],
        ),
        TypeShape::MyBatisPage => Field::object(
            name,
            vec![
                element_array("records", element),
                Field::new("total", Kind::Long),
                Field::new("size", Kind::Long),
                Field::new("current", Kind::Long),
                Field::new("pages", Kind::Long),
            ],
        ),
    }
}

fn element_array(name: &str, element: &Field) -> Field {
    let mut field = Field::new(name, Kind::Array(Box::new(element.kind.clone())));
    field.children = element.children.clone();
    field.enum_values = element.enum_values.clone();
    field
}

fn shape_or_array(ty: &TypeRef, from: &ClassInfo, simple: &str, shape: TypeShape) -> TypeShape {
    if is_other_explicit(ty, from, simple) { TypeShape::ElementArray } else { shape }
}

/// `ty` 是否来自某个包：全限定名前缀、显式 import 或通配 import。
fn is_from(ty: &TypeRef, from: &ClassInfo, package: &str) -> bool {
    if ty.name.contains('.') {
        return ty.name.strip_prefix(package).is_some_and(|rest| rest.starts_with('.'));
    }
    let simple = ty.simple_name();
    if let Some(import) = explicit_import(from, simple) {
        return import.starts_with(&format!("{package}."));
    }
    from.imports.iter().any(|import| import == &format!("{package}.*"))
}

/// 显式 import / FQN 指向的不是已知分页包（例如 PageHelper 的 `Page`）。
fn is_other_explicit(ty: &TypeRef, from: &ClassInfo, simple: &str) -> bool {
    if ty.name.contains('.') {
        return !ty.name.starts_with(SPRING_DATA) && !ty.name.starts_with(MYBATIS_BASE);
    }
    let Some(import) = explicit_import(from, simple) else {
        return false;
    };
    !import.starts_with(SPRING_DATA) && !import.starts_with(MYBATIS_BASE)
}

fn explicit_import<'a>(from: &'a ClassInfo, simple: &str) -> Option<&'a str> {
    let suffix = format!(".{simple}");
    from.imports
        .iter()
        .find(|import| !import.ends_with(".*") && (*import == simple || import.ends_with(&suffix)))
        .map(String::as_str)
}

/// 用户配置的类型结构（`typeShapes` 多行 JSON）。
#[derive(Clone, Debug, Default)]
pub struct TypeShapes {
    entries: Vec<ShapeEntry>,
}

#[derive(Clone, Debug)]
struct ShapeEntry {
    key: String,
    fields: Vec<ShapeField>,
}

#[derive(Clone, Debug)]
struct ShapeField {
    name: String,
    kind: ShapeKind,
    desc: String,
    required: bool,
    enum_values: Vec<String>,
    children: Vec<ShapeField>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShapeKind {
    String,
    Int,
    Long,
    Number,
    Boolean,
    Object,
    Map,
    Element,
    ElementArray,
}

impl TypeShapes {
    /// 解析设置里的 JSON；非法条目会跳过并从 `warnings` 返回，不影响导出。
    pub fn parse(raw: &str) -> (Self, Vec<String>) {
        if raw.trim().is_empty() {
            return (Self::default(), Vec::new());
        }
        let value = match serde_json::from_str::<Value>(raw) {
            Ok(value) => value,
            Err(error) => return (Self::default(), vec![format!("不是合法 JSON：{error}")]),
        };
        let Value::Object(object) = value else {
            return (Self::default(), vec!["顶层必须是对象：{类型名: {fields: [...]}}".to_string()]);
        };

        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for (key, value) in &object {
            let key = key.trim().to_string();
            if key.is_empty() {
                warnings.push("类型名为空".to_string());
                continue;
            }
            match parse_shape_entry(value) {
                Ok(fields) => entries.push(ShapeEntry { key, fields }),
                Err(error) => warnings.push(format!("{key}: {error}")),
            }
        }
        (TypeShapes { entries }, warnings)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 是否有匹配的用户配置；避免为没有配置的外部类型白展开元素。
    pub fn has_match(&self, ty: &TypeRef, from: &ClassInfo) -> bool {
        self.find(ty, from).is_some()
    }

    /// 按外部类型的 FQN/import/简单名匹配用户配置，并构造字段。
    pub fn build_matched(&self, ty: &TypeRef, from: &ClassInfo, element: &Field) -> Option<Vec<Field>> {
        self.find(ty, from).map(|fields| self.build_fields(fields, element))
    }

    /// 项目内类按 FQN/简单名匹配用户配置。
    pub fn build_matched_for_class(&self, fqn: &str, simple: &str, element: &Field) -> Option<Vec<Field>> {
        self.find_for_class(fqn, simple).map(|fields| self.build_fields(fields, element))
    }

    fn find(&self, ty: &TypeRef, from: &ClassInfo) -> Option<&[ShapeField]> {
        let simple = ty.simple_name();
        if let Some(fqn) = type_name_hint(ty, from) {
            if let Some(entry) = self.entries.iter().find(|entry| entry.key == fqn) {
                return Some(&entry.fields);
            }
        } else if !ty.name.contains('.') {
            for entry in &self.entries {
                if entry.key.ends_with(&format!(".{simple}")) && wildcard_imports(&entry.key, simple, from) {
                    return Some(&entry.fields);
                }
            }
        }
        self.entries.iter().find(|entry| entry.key == simple).map(|entry| entry.fields.as_slice())
    }

    fn find_for_class(&self, fqn: &str, simple: &str) -> Option<&[ShapeField]> {
        self.entries
            .iter()
            .find(|entry| entry.key == fqn)
            .or_else(|| self.entries.iter().find(|entry| entry.key == simple))
            .map(|entry| entry.fields.as_slice())
    }

    fn build_fields(&self, fields: &[ShapeField], element: &Field) -> Vec<Field> {
        fields.iter().map(|field| build_shape_field(field, element)).collect()
    }
}

/// 用户字段覆盖同名的基础字段，新字段追加到末尾。
pub fn merge_fields(mut base: Vec<Field>, extra: Vec<Field>) -> Vec<Field> {
    for field in extra {
        if let Some(existing) = base.iter_mut().find(|existing| existing.name == field.name) {
            *existing = field;
        } else {
            base.push(field);
        }
    }
    base
}

fn parse_shape_entry(value: &Value) -> Result<Vec<ShapeField>, String> {
    let object = value.as_object().ok_or("值必须是对象")?;
    let fields = object.get("fields").ok_or("缺少 fields 数组")?;
    let fields = fields.as_array().ok_or("fields 必须是数组")?;

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (index, field) in fields.iter().enumerate() {
        let parsed = parse_shape_field(field).map_err(|error| format!("fields[{index}]: {error}"))?;
        if !seen.insert(parsed.name.clone()) {
            return Err(format!("fields[{index}]: 字段名重复：{}", parsed.name));
        }
        out.push(parsed);
    }
    Ok(out)
}

fn parse_shape_field(value: &Value) -> Result<ShapeField, String> {
    let object = value.as_object().ok_or("字段必须是对象")?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or("缺少 name")?;
    let type_name = object.get("type").and_then(Value::as_str).ok_or("缺少 type")?;
    let kind = parse_shape_kind(type_name)?;
    let desc = object.get("desc").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let required = object.get("required").and_then(Value::as_bool).unwrap_or(false);
    let enum_values = match object.get("enum") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string).ok_or_else(|| "enum 只能包含字符串".to_string()))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err("enum 必须是数组".to_string()),
        None => Vec::new(),
    };
    let children = match object.get("children") {
        Some(Value::Array(items)) if kind == ShapeKind::Object => {
            let mut children = Vec::new();
            let mut seen = HashSet::new();
            for (index, child) in items.iter().enumerate() {
                let parsed = parse_shape_field(child).map_err(|error| format!("children[{index}]: {error}"))?;
                if !seen.insert(parsed.name.clone()) {
                    return Err(format!("children[{index}]: 字段名重复：{}", parsed.name));
                }
                children.push(parsed);
            }
            children
        }
        Some(Value::Array(_)) => return Err("只有 object 支持 children".to_string()),
        Some(_) => return Err("children 必须是数组".to_string()),
        None => Vec::new(),
    };

    Ok(ShapeField { name: name.to_string(), kind, desc, required, enum_values, children })
}

fn parse_shape_kind(raw: &str) -> Result<ShapeKind, String> {
    Ok(match raw.trim() {
        "string" => ShapeKind::String,
        "int" | "integer" => ShapeKind::Int,
        "long" => ShapeKind::Long,
        "number" => ShapeKind::Number,
        "boolean" | "bool" => ShapeKind::Boolean,
        "object" => ShapeKind::Object,
        "map" => ShapeKind::Map,
        "T" => ShapeKind::Element,
        "T[]" => ShapeKind::ElementArray,
        other => return Err(format!("不支持的 type：{other}")),
    })
}

fn build_shape_field(field: &ShapeField, element: &Field) -> Field {
    let mut built = match field.kind {
        ShapeKind::String => Field::new(&field.name, Kind::String),
        ShapeKind::Int => Field::new(&field.name, Kind::Int),
        ShapeKind::Long => Field::new(&field.name, Kind::Long),
        ShapeKind::Number => Field::new(&field.name, Kind::Number),
        ShapeKind::Boolean => Field::new(&field.name, Kind::Boolean),
        ShapeKind::Object => {
            let children = field.children.iter().map(|child| build_shape_field(child, element)).collect();
            Field::object(&field.name, children)
        }
        ShapeKind::Map => Field::new(&field.name, Kind::Map),
        ShapeKind::Element => {
            let mut built = element.clone();
            built.name = field.name.clone();
            built
        }
        ShapeKind::ElementArray => element_array(&field.name, element),
    };

    built.desc = field.desc.clone();
    built.required = field.required;
    if !field.enum_values.is_empty() {
        built.enum_values = field.enum_values.clone();
    }
    built
}

fn type_name_hint(ty: &TypeRef, from: &ClassInfo) -> Option<String> {
    if ty.name.contains('.') {
        return Some(ty.name.clone());
    }
    explicit_import(from, ty.simple_name()).map(str::to_string)
}

fn wildcard_imports(key: &str, simple: &str, from: &ClassInfo) -> bool {
    let Some(package) = key.strip_suffix(&format!(".{simple}")) else {
        return false;
    };
    from.imports.iter().any(|import| import == &format!("{package}.*"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class_with_imports(imports: &[&str]) -> ClassInfo {
        ClassInfo { imports: imports.iter().map(|import| import.to_string()).collect(), ..ClassInfo::default() }
    }

    fn user_element() -> Field {
        Field::object("", vec![Field::new("id", Kind::Long)])
    }

    #[test]
    fn detects_spring_and_mybatis_pages_by_import() {
        let spring = class_with_imports(&["org.springframework.data.domain.Page"]);
        assert_eq!(detect(&TypeRef::named("Page"), &spring), Some(TypeShape::SpringPage));

        let mybatis = class_with_imports(&["com.baomidou.mybatisplus.extension.plugins.pagination.Page"]);
        assert_eq!(detect(&TypeRef::named("Page"), &mybatis), Some(TypeShape::MyBatisPage));

        let spring_fqn = TypeRef::named("org.springframework.data.domain.PageImpl");
        assert_eq!(detect(&spring_fqn, &ClassInfo::default()), Some(TypeShape::SpringPage));
    }

    #[test]
    fn ambiguous_or_other_page_falls_back_to_array() {
        assert_eq!(detect(&TypeRef::named("Page"), &ClassInfo::default()), Some(TypeShape::ElementArray));

        let page_helper = class_with_imports(&["com.github.pagehelper.Page"]);
        assert_eq!(detect(&TypeRef::named("Page"), &page_helper), Some(TypeShape::ElementArray));

        // 全限定名优先于 import：不能因为类里 import 了 Spring Data 的 Page，
        // 就把另一个 FQN 的 Page 误认为 Spring Data。
        let spring_import = class_with_imports(&["org.springframework.data.domain.Page"]);
        assert_eq!(
            detect(&TypeRef::named("com.foo.Page"), &spring_import),
            Some(TypeShape::ElementArray)
        );

        let window = class_with_imports(&["org.springframework.data.domain.Window"]);
        assert_eq!(detect(&TypeRef::named("Window"), &window), Some(TypeShape::ElementArray));
    }

    #[test]
    fn builds_spring_page_fields_with_element_children() {
        let page = build(TypeShape::SpringPage, "data", &user_element());
        assert_eq!(page.kind, Kind::Object);
        let names: Vec<&str> = page.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "content",
                "totalElements",
                "totalPages",
                "number",
                "size",
                "numberOfElements",
                "first",
                "last",
                "empty",
            ]
        );
        assert_eq!(page.children[0].kind.label(), "object[]");
        assert_eq!(page.children[0].children[0].name, "id");
        assert_eq!(page.children[1].kind, Kind::Long);
    }

    #[test]
    fn builds_slice_and_mybatis_fields() {
        let slice = build(TypeShape::SpringSlice, "data", &user_element());
        assert!(slice.children.iter().any(|field| field.name == "hasNext"));
        assert!(!slice.children.iter().any(|field| field.name == "totalElements"));

        let mybatis = build(TypeShape::MyBatisPage, "data", &user_element());
        let names: Vec<&str> = mybatis.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["records", "total", "size", "current", "pages"]);
        assert_eq!(mybatis.children[0].kind.label(), "object[]");
    }

    #[test]
    fn element_array_keeps_element_fields() {
        let array = build(TypeShape::ElementArray, "data", &user_element());
        assert_eq!(array.kind.label(), "object[]");
        assert_eq!(array.children[0].name, "id");
    }

    fn shapes(raw: &str) -> TypeShapes {
        let (shapes, warnings) = TypeShapes::parse(raw);
        assert!(warnings.is_empty(), "{warnings:?}");
        shapes
    }

    #[test]
    fn parses_and_builds_user_shapes() {
        let shapes = shapes(
            r#"{
              "com.acme.PageResult": {
                "fields": [
                  { "name": "pageNo", "type": "int", "desc": "页码" },
                  { "name": "records", "type": "T[]" }
                ]
              }
            }"#,
        );
        let fields = shapes
            .build_matched(&TypeRef::named("com.acme.PageResult"), &ClassInfo::default(), &user_element())
            .expect("shape");

        assert_eq!(fields[0].name, "pageNo");
        assert_eq!(fields[0].desc, "页码");
        assert_eq!(fields[1].kind.label(), "object[]");
        assert_eq!(fields[1].children[0].name, "id");
    }

    #[test]
    fn matches_wildcard_imports() {
        let shapes = shapes(
            r#"{
              "com.acme.common.PageResult": { "fields": [ { "name": "total", "type": "long" } ] }
            }"#,
        );
        let from = class_with_imports(&["com.acme.common.*"]);
        let fields = shapes
            .build_matched(&TypeRef::named("PageResult"), &from, &user_element())
            .expect("shape");
        assert_eq!(fields[0].name, "total");
    }

    #[test]
    fn merge_fields_keeps_base_and_user_overrides() {
        let base = vec![
            Field::new("total", Kind::Long),
            Field::new("content", Kind::Array(Box::new(Kind::Object))),
        ];
        let extra = vec![Field::new("total", Kind::Int), Field::new("pageNo", Kind::Int)];
        let merged = merge_fields(base, extra);
        let names: Vec<&str> = merged.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["total", "content", "pageNo"]);
        assert_eq!(merged[0].kind, Kind::Int);
    }

    #[test]
    fn invalid_user_config_is_reported() {
        let (shapes, warnings) = TypeShapes::parse("{");
        assert!(shapes.is_empty());
        assert_eq!(warnings.len(), 1);

        let (shapes, warnings) =
            TypeShapes::parse(r#"{"com.acme.X": {"fields": [{"name":"a","type":"wat"}]}}"#);
        assert!(shapes.is_empty());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn builds_custom_page_shape_with_element_and_children() {
        let shapes = shapes(
            r#"{
              "com.acme.CustomPage": {
                "fields": [
                  { "name": "rows", "type": "T[]" },
                  { "name": "pageable", "type": "object", "children": [ { "name": "page", "type": "int" } ] }
                ]
              }
            }"#,
        );
        let fields = shapes
            .build_matched(&TypeRef::named("com.acme.CustomPage"), &ClassInfo::default(), &user_element())
            .expect("shape");
        assert_eq!(fields[0].name, "rows");
        assert_eq!(fields[0].children[0].name, "id");
        assert_eq!(fields[1].children[0].name, "page");
    }
}
