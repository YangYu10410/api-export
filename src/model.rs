//! 统一数据模型。
//!
//! 两层结构：
//! - **Java 语法元素**（`TypeRef` / `TypeArg` / `Annotation` / `ArgValue` / `Javadoc`）：
//!   解析器的输出，只描述源码结构，不含语义。
//! - **API 模型**（`ApiDoc` / `Field` / `Param` / `Kind` / `HttpMethod`）：
//!   Spring 映射器的输出，也是 Markdown 与 YAPI 两边的唯一输入。
//!
//! 本文件不含任何 IO，所有逻辑都能在宿主机 `cargo test` 下跑。

use std::collections::BTreeMap;

// ============================ API 模型 ============================

/// HTTP 方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Head,
    Options,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Head => "HEAD",
            HttpMethod::Options => "OPTIONS",
        }
    }

    /// 兼容 `GET`、`RequestMethod.GET`、`get` 三种写法。
    pub fn parse(raw: &str) -> Option<Self> {
        let name = raw.rsplit('.').next().unwrap_or(raw).trim().to_ascii_uppercase();
        Some(match name.as_str() {
            "GET" => HttpMethod::Get,
            "POST" => HttpMethod::Post,
            "PUT" => HttpMethod::Put,
            "DELETE" => HttpMethod::Delete,
            "PATCH" => HttpMethod::Patch,
            "HEAD" => HttpMethod::Head,
            "OPTIONS" => HttpMethod::Options,
            _ => return None,
        })
    }
}

impl Default for HttpMethod {
    fn default() -> Self {
        HttpMethod::Post
    }
}

/// JSON 类型（决定 Markdown 表格里的类型名、demo 值、JSON Schema 的 `type`）。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Unknown,
    String,
    Int,
    Long,
    Number,
    Boolean,
    Object,
    Map,
    Array(Box<Kind>),
}

impl Kind {
    /// Markdown 表格里的类型名，沿用 easy-yapi 的写法（`int` / `object[]` / `map`…）。
    pub fn label(&self) -> String {
        match self {
            Kind::Unknown | Kind::Object => "object".to_string(),
            Kind::String => "string".to_string(),
            Kind::Int => "int".to_string(),
            Kind::Long => "long".to_string(),
            Kind::Number => "number".to_string(),
            Kind::Boolean => "boolean".to_string(),
            Kind::Map => "map".to_string(),
            Kind::Array(inner) => format!("{}[]", inner.label()),
        }
    }

    /// 数组的元素类型。
    pub fn element(&self) -> Option<&Kind> {
        match self {
            Kind::Array(inner) => Some(inner),
            _ => None,
        }
    }

    /// JSON Schema 的 `type` 字段。
    pub fn schema_type(&self) -> &'static str {
        match self {
            Kind::String => "string",
            Kind::Int | Kind::Long => "integer",
            Kind::Number => "number",
            Kind::Boolean => "boolean",
            Kind::Map | Kind::Object | Kind::Unknown => "object",
            Kind::Array(_) => "array",
        }
    }
}

/// 字段树节点。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub desc: String,
    pub required: bool,
    /// 仅 `object` / `array<object>` 有值，按声明顺序。
    pub children: Vec<Field>,
    /// 仅枚举类型有值。
    pub enum_values: Vec<String>,
}

impl Field {
    pub fn new(name: impl Into<String>, kind: Kind) -> Self {
        Field { name: name.into(), kind, ..Field::default() }
    }

    pub fn object(name: impl Into<String>, children: Vec<Field>) -> Self {
        Field { name: name.into(), kind: Kind::Object, children, ..Field::default() }
    }

    pub fn array_of(name: impl Into<String>, element: Kind) -> Self {
        Field { name: name.into(), kind: Kind::Array(Box::new(element)), ..Field::default() }
    }

    pub fn with_desc(mut self, desc: impl Into<String>) -> Self {
        self.desc = desc.into();
        self
    }

    pub fn as_required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn with_enum(mut self, values: Vec<String>) -> Self {
        self.enum_values = values;
        self
    }
}

/// 表格型参数（header / path / query / form 共用）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Param {
    pub name: String,
    pub value: String,
    pub desc: String,
    pub required: bool,
    /// 参数 schema 类型（OpenAPI / cURL 用）。
    pub kind: Kind,
    /// 仅 form 有效：`MultipartFile` 这类文件字段。
    pub is_file: bool,
}

impl Param {
    pub fn new(name: impl Into<String>) -> Self {
        Param { name: name.into(), ..Param::default() }
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn with_desc(mut self, desc: impl Into<String>) -> Self {
        self.desc = desc.into();
        self
    }

    pub fn as_required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// 一个接口的全部信息。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApiDoc {
    /// 所属 Controller 的简单类名，用于分组与 YAPI 分类名。
    pub controller: String,
    /// Controller 的描述（类 Javadoc 首行 / `@Api`），YAPI 分类描述用。
    pub controller_desc: String,
    /// 接口名：方法 Javadoc 首行 > `@ApiOperation.value` > 方法名。
    pub name: String,
    /// 接口描述（可多行）。
    pub desc: String,
    pub path: String,
    pub method: HttpMethod,
    /// 方法声明所在文件与 1-based 行范围（右键方法级操作用）。
    pub source_file: String,
    pub source_line: usize,
    pub source_line_end: usize,
    /// 显式声明的 header（不含自动补充的 Content-Type）。
    pub headers: Vec<Param>,
    pub path_params: Vec<Param>,
    pub query: Vec<Param>,
    pub form: Vec<Param>,
    pub body: Option<Field>,
    pub response: Option<Field>,
}

impl ApiDoc {
    /// 是否存在文件上传字段。
    pub fn is_multipart(&self) -> bool {
        self.form.iter().any(|p| p.is_file)
    }

    /// 由请求内容推导的 Content-Type；无请求体时返回 `None`。
    pub fn content_type(&self) -> Option<&'static str> {
        if self.is_multipart() {
            Some("multipart/form-data")
        } else if self.body.is_some() {
            Some("application/json")
        } else if !self.form.is_empty() {
            Some("application/x-www-form-urlencoded")
        } else {
            None
        }
    }

    /// 渲染与推送时实际使用的 header 列表：自动补一条 Content-Type（若用户没写）。
    pub fn effective_headers(&self) -> Vec<Param> {
        let mut out = self.headers.clone();
        if let Some(ct) = self.content_type() {
            if !out.iter().any(|h| h.name.eq_ignore_ascii_case("content-type")) {
                out.insert(
                    0,
                    Param {
                        name: "Content-Type".to_string(),
                        value: ct.to_string(),
                        desc: String::new(),
                        required: false,
                        kind: Kind::String,
                        is_file: false,
                    },
                );
            }
        }
        out
    }
}

// ============================ Java 语法元素 ============================

/// 类型引用：`java.util.List<com.x.User>` → `name="java.util.List"`, `args=[Type(User)]`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeRef {
    pub name: String,
    pub args: Vec<TypeArg>,
    pub dims: u8,
}

impl TypeRef {
    pub fn named(name: impl Into<String>) -> Self {
        TypeRef { name: name.into(), args: Vec::new(), dims: 0 }
    }

    pub fn simple_name(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }

    /// 是否同一个类型参数名（如 `T`），用于泛型替换。
    pub fn is_param(&self, name: &str) -> bool {
        self.args.is_empty() && self.dims == 0 && self.name == name
    }
}

/// 泛型实参。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeArg {
    Type(TypeRef),
    /// `?` / `? extends X` / `? super X`
    Wildcard(Option<TypeRef>),
}

impl TypeArg {
    pub fn as_type(&self) -> Option<&TypeRef> {
        match self {
            TypeArg::Type(t) => Some(t),
            TypeArg::Wildcard(t) => t.as_ref(),
        }
    }
}

/// 注解实参的值。
#[derive(Clone, Debug, PartialEq)]
pub enum ArgValue {
    Str(String),
    Bool(bool),
    Int(i64),
    /// 枚举常量：`RequestMethod.GET`
    Enum(String),
    Array(Vec<ArgValue>),
    /// 其它表达式（`Xxx.class`、常量引用、拼接结果等），保留原文。
    Raw(String),
}

impl ArgValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            ArgValue::Str(s) => Some(s),
            ArgValue::Enum(s) => Some(s),
            ArgValue::Raw(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            ArgValue::Bool(b) => Some(*b),
            ArgValue::Str(s) if s == "true" => Some(true),
            ArgValue::Str(s) if s == "false" => Some(false),
            _ => None,
        }
    }

    /// 展开成字符串列表：单值视作一个元素，数组逐个展开。
    pub fn as_strings(&self) -> Vec<String> {
        match self {
            ArgValue::Array(items) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            other => other.as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
        }
    }

    /// 展开成值列表，保留原始类型（用于区分字符串字面量与常量引用）。
    pub fn items(&self) -> Vec<&ArgValue> {
        match self {
            ArgValue::Array(items) => items.iter().collect(),
            other => vec![other],
        }
    }
}

/// 注解：`@RequestMapping(path = "/a")` → `name="RequestMapping"`, `args=[(Some("path"), Str("/a"))]`。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotation {
    pub name: String,
    /// 具名参数是 `Some(name)`，位置参数是 `None`。
    pub args: Vec<(Option<String>, ArgValue)>,
}

impl Annotation {
    pub fn simple_name(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }

    pub fn is(&self, simple: &str) -> bool {
        self.simple_name() == simple
    }

    pub fn arg(&self, name: &str) -> Option<&ArgValue> {
        self.args.iter().find(|(k, _)| k.as_deref() == Some(name)).map(|(_, v)| v)
    }

    pub fn positional(&self) -> Option<&ArgValue> {
        self.args.iter().find(|(k, _)| k.is_none()).map(|(_, v)| v)
    }

    pub fn string(&self, name: &str) -> Option<String> {
        self.arg(name).and_then(|v| v.as_str()).map(str::to_string)
    }

    pub fn strings(&self, name: &str) -> Vec<String> {
        self.arg(name).map(ArgValue::as_strings).unwrap_or_default()
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        self.arg(name).and_then(ArgValue::as_bool)
    }

    /// 路径/名称类注解的取值：`value` > `path` > 位置参数。
    pub fn value_or_path(&self) -> Vec<String> {
        let direct = self.strings("value");
        if !direct.is_empty() {
            return direct;
        }
        let path = self.strings("path");
        if !path.is_empty() {
            return path;
        }
        self.positional().map(ArgValue::as_strings).unwrap_or_default()
    }

    /// 同 `value_or_path`，但保留字面量/常量引用的区别。
    pub fn value_or_path_values(&self) -> Vec<&ArgValue> {
        for key in ["value", "path"] {
            if let Some(value) = self.arg(key) {
                let items = value.items();
                if !items.is_empty() {
                    return items;
                }
            }
        }
        self.positional().map(ArgValue::items).unwrap_or_default()
    }
}

/// Javadoc：`desc` 是第一个 `@tag` 之前的正文；`params` 是 `@param name desc`。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Javadoc {
    pub desc: String,
    pub params: BTreeMap<String, String>,
    pub ret: String,
}

impl Javadoc {
    pub fn is_empty(&self) -> bool {
        self.desc.trim().is_empty() && self.params.is_empty() && self.ret.trim().is_empty()
    }

    /// 第一行非空文本。
    pub fn summary(&self) -> String {
        self.desc
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_method_parses_three_spellings() {
        assert_eq!(HttpMethod::parse("get"), Some(HttpMethod::Get));
        assert_eq!(HttpMethod::parse("RequestMethod.POST"), Some(HttpMethod::Post));
        assert_eq!(HttpMethod::parse(" DELETE "), Some(HttpMethod::Delete));
        assert_eq!(HttpMethod::parse("CONNECT"), None);
    }

    #[test]
    fn kind_labels_match_easy_yapi() {
        assert_eq!(Kind::Array(Box::new(Kind::Object)).label(), "object[]");
        assert_eq!(Kind::Array(Box::new(Kind::String)).label(), "string[]");
        assert_eq!(Kind::Map.label(), "map");
        assert_eq!(Kind::Unknown.label(), "object");
    }

    #[test]
    fn content_type_follows_the_payload() {
        let mut doc = ApiDoc::default();
        assert_eq!(doc.content_type(), None);
        doc.query.push(Param::new("q"));
        assert_eq!(doc.content_type(), None, "query 不算请求体");
        doc.form.push(Param::new("a"));
        assert_eq!(doc.content_type(), Some("application/x-www-form-urlencoded"));
        doc.form[0].is_file = true;
        assert_eq!(doc.content_type(), Some("multipart/form-data"));
        doc.body = Some(Field::new("", Kind::Object));
        assert_eq!(doc.content_type(), Some("multipart/form-data"), "文件优先");
    }

    #[test]
    fn effective_headers_adds_content_type_once() {
        let mut doc = ApiDoc::default();
        doc.body = Some(Field::new("", Kind::Object));
        let headers = doc.effective_headers();
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].name, "Content-Type");
        assert_eq!(headers[0].value, "application/json");

        doc.headers.push(Param::new("content-type").with_value("application/json;charset=UTF-8"));
        let headers = doc.effective_headers();
        assert_eq!(headers.len(), 1, "用户写了就不再补");
        assert_eq!(headers[0].value, "application/json;charset=UTF-8");
    }

    #[test]
    fn annotation_reads_value_path_and_positional() {
        let ann = Annotation {
            name: "RequestMapping".into(),
            args: vec![(Some("path".into()), ArgValue::Array(vec![
                ArgValue::Str("/a".into()),
                ArgValue::Str("/b".into()),
            ]))],
        };
        assert_eq!(ann.value_or_path(), vec!["/a".to_string(), "/b".to_string()]);

        let positional = Annotation {
            name: "GetMapping".into(),
            args: vec![(None, ArgValue::Str("/c".into()))],
        };
        assert_eq!(positional.value_or_path(), vec!["/c".to_string()]);

        let empty = Annotation { name: "PostMapping".into(), args: vec![] };
        assert!(empty.value_or_path().is_empty());
    }

    #[test]
    fn javadoc_summary_skips_blank_lines() {
        let doc = Javadoc { desc: "\n\n  第一行\n第二行".into(), ..Javadoc::default() };
        assert_eq!(doc.summary(), "第一行");
    }
}
