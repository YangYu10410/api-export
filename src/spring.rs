//! Spring MVC 注解 → `ApiDoc`。
//!
//! 规则见 `docs/SPEC.md` §1；这里的实现刻意保持"只看声明"，不做类型推断。

use crate::java::parser::{ClassInfo, MethodDecl, ParamDecl};
use crate::java::TypeIndex;
use crate::model::{Annotation, ApiDoc, Field, HttpMethod, Param, TypeRef};
use crate::resolve::{is_file_type, is_simple_type, Resolver, DEFAULT_REQUIRED_ANNOTATIONS};
use crate::type_shape::TypeShapes;

/// 识别为映射注解的简单名。
const MAPPING_ANNOTATIONS: [&str; 6] =
    ["GetMapping", "PostMapping", "PutMapping", "DeleteMapping", "PatchMapping", "RequestMapping"];

/// 不参与参数建模的类型（容器/框架对象）。
const IGNORED_PARAM_TYPES: [&str; 10] = [
    "HttpServletRequest",
    "HttpServletResponse",
    "ServletRequest",
    "ServletResponse",
    "BindingResult",
    "Errors",
    "Model",
    "ModelMap",
    "ModelAndView",
    "SessionStatus",
];

pub struct SpringOptions {
    /// 识别为 Controller 的注解（简单名，不含 `@`）。
    pub controller_annotations: Vec<String>,
    pub max_depth: usize,
    /// 用户配置的类型结构（`typeShapes`）。
    pub type_shapes: TypeShapes,
}

impl Default for SpringOptions {
    fn default() -> Self {
        SpringOptions {
            controller_annotations: vec!["RestController".to_string(), "Controller".to_string()],
            max_depth: 10,
            type_shapes: TypeShapes::default(),
        }
    }
}

pub struct Spring<'a> {
    index: &'a TypeIndex,
    options: &'a SpringOptions,
    resolver: Resolver<'a>,
}

impl<'a> Spring<'a> {
    pub fn new(index: &'a TypeIndex, options: &'a SpringOptions) -> Self {
        Spring {
            index,
            options,
            resolver: Resolver::with_shapes(index, options.max_depth, options.type_shapes.clone()),
        }
    }

    pub fn is_controller(&self, class: &ClassInfo) -> bool {
        self.options.controller_annotations.iter().any(|ann| self.index.has_annotation_in_chain(class, ann))
    }

    pub fn controllers(&self) -> Vec<&'a ClassInfo> {
        self.index.classes().iter().filter(|class| self.is_controller(class)).collect()
    }

    /// 把一个 Controller 拆成若干接口（类级路径 × 方法级路径的笛卡尔积）。
    pub fn collect(&self, class: &ClassInfo) -> Vec<ApiDoc> {
        let controller_desc = controller_desc(class);
        let class_mapping = class_mapping(self.index, class);

        let mut class_paths = class_mapping.map(Annotation::value_or_path).unwrap_or_default();
        if class_paths.is_empty() {
            class_paths.push(String::new());
        }

        let mut docs = Vec::new();
        for method in &class.methods {
            if method.ret.is_none() {
                continue; // 构造器
            }
            let Some(mapping) = method_mapping(method) else { continue };

            let mut method_paths = mapping.value_or_path();
            if method_paths.is_empty() {
                method_paths.push(String::new());
            }
            let http_method = http_method(mapping, class_mapping);

            for class_path in &class_paths {
                for method_path in &method_paths {
                    let mut doc = ApiDoc {
                        controller: class.simple.clone(),
                        controller_desc: controller_desc.clone(),
                        name: method_name(method),
                        desc: method_desc(method),
                        path: join_path(class_path, method_path),
                        method: http_method,
                        ..ApiDoc::default()
                    };
                    self.fill_params(class, method, &mut doc);
                    doc.response = self.response_of(class, method);
                    docs.push(doc);
                }
            }
        }
        docs
    }

    fn fill_params(&self, class: &ClassInfo, method: &MethodDecl, doc: &mut ApiDoc) {
        for param in &method.params {
            self.classify_param(class, method, param, doc);
        }
    }

    fn classify_param(&self, class: &ClassInfo, method: &MethodDecl, param: &ParamDecl, doc: &mut ApiDoc) {
        let simple = param.ty.simple_name();
        if IGNORED_PARAM_TYPES.contains(&simple) {
            return;
        }
        let find = |name: &str| param.annotations.iter().find(|a| a.is(name));

        if find("RequestBody").is_some() {
            doc.body = Some(self.resolver.build(&param.ty, class));
            return;
        }

        if find("ModelAttribute").is_some() {
            let as_form = doc.method != HttpMethod::Get;
            self.expand_params(class, &param.ty, method, doc, as_form);
            return;
        }

        if let Some(ann) = find("RequestHeader") {
            let name = param_name(param, Some(ann));
            let header = Param {
                name: name.clone(),
                value: default_value(ann),
                desc: describe_param(param, method, &name),
                required: param_required(param, Some(ann)),
                is_file: false,
            };
            doc.headers.push(header);
            return;
        }

        if let Some(ann) = find("PathVariable") {
            let name = param_name(param, Some(ann));
            doc.path_params.push(Param {
                name: name.clone(),
                value: String::new(),
                desc: describe_param(param, method, &name),
                required: true,
                is_file: false,
            });
            return;
        }

        if let Some(ann) = find("CookieValue") {
            let name = param_name(param, Some(ann));
            let note = format!("需要 Cookie: {name}");
            doc.desc = if doc.desc.trim().is_empty() {
                note
            } else {
                format!("{}\n\n{}", doc.desc.trim_end(), note)
            };
            return;
        }

        if let Some(ann) = find("RequestParam") {
            let name = param_name(param, Some(ann));
            if is_file_type(&param.ty) {
                doc.form.push(Param {
                    name: name.clone(),
                    value: String::new(),
                    desc: describe_param(param, method, &name),
                    required: param_required(param, Some(ann)),
                    is_file: true,
                });
                return;
            }
            doc.query.push(Param {
                name: name.clone(),
                value: default_value(ann),
                desc: describe_param(param, method, &name),
                required: param_required(param, Some(ann)),
                is_file: false,
            });
            return;
        }

        if let Some(ann) = find("RequestPart") {
            let name = param_name(param, Some(ann));
            doc.form.push(Param {
                name: name.clone(),
                value: String::new(),
                desc: describe_param(param, method, &name),
                required: param_required(param, Some(ann)),
                is_file: true,
            });
            return;
        }

        if is_file_type(&param.ty) {
            doc.form.push(Param {
                name: param.name.clone(),
                value: String::new(),
                desc: describe_param(param, method, &param.name),
                required: param_required(param, None),
                is_file: true,
            });
            return;
        }

        if is_simple_type(&param.ty) {
            // 无注解的简单类型：Spring 从请求参数里取，任何方法都算 query。
            doc.query.push(Param {
                name: param.name.clone(),
                value: String::new(),
                desc: describe_param(param, method, &param.name),
                required: param_required(param, None),
                is_file: false,
            });
            return;
        }

        // 无注解的复合对象：GET 展开成 query，其它展开成 form。
        let as_form = doc.method != HttpMethod::Get;
        self.expand_params(class, &param.ty, method, doc, as_form);
    }

    fn expand_params(
        &self,
        class: &ClassInfo,
        ty: &TypeRef,
        method: &MethodDecl,
        doc: &mut ApiDoc,
        as_form: bool,
    ) {
        for field in self.resolver.fields_of(ty, class) {
            let param = Param {
                name: field.name.clone(),
                value: String::new(),
                desc: if field.desc.is_empty() {
                    describe_param_by_name(method, &field.name)
                } else {
                    field.desc.clone()
                },
                required: field.required,
                is_file: false,
            };
            if as_form {
                doc.form.push(param);
            } else {
                doc.query.push(param);
            }
        }
    }

    fn response_of(&self, class: &ClassInfo, method: &MethodDecl) -> Option<Field> {
        let ty = method.ret.as_ref()?;
        if matches!(ty.simple_name(), "void" | "Void") {
            return None;
        }
        Some(self.resolver.build(ty, class))
    }
}

fn class_mapping<'a>(index: &'a TypeIndex, class: &'a ClassInfo) -> Option<&'a Annotation> {
    index.class_chain(class).into_iter().find_map(|node| node.annotation("RequestMapping"))
}

fn method_mapping(method: &MethodDecl) -> Option<&Annotation> {
    method.annotations.iter().find(|a| MAPPING_ANNOTATIONS.contains(&a.simple_name()))
}

fn http_method(mapping: &Annotation, class_mapping: Option<&Annotation>) -> HttpMethod {
    match mapping.simple_name() {
        "GetMapping" => return HttpMethod::Get,
        "PostMapping" => return HttpMethod::Post,
        "PutMapping" => return HttpMethod::Put,
        "DeleteMapping" => return HttpMethod::Delete,
        "PatchMapping" => return HttpMethod::Patch,
        _ => {}
    }
    if let Some(method) = mapping.strings("method").first().and_then(|raw| HttpMethod::parse(raw)) {
        return method;
    }
    if let Some(class_mapping) = class_mapping {
        if let Some(method) = class_mapping.strings("method").first().and_then(|raw| HttpMethod::parse(raw)) {
            return method;
        }
    }
    HttpMethod::Post
}

fn controller_desc(class: &ClassInfo) -> String {
    for name in ["Api", "Tag"] {
        if let Some(ann) = class.annotation(name) {
            let text = ann
                .strings("tags")
                .into_iter()
                .next()
                .or_else(|| ann.string("name"))
                .or_else(|| ann.string("value"))
                .unwrap_or_default();
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    let summary = class.doc.summary();
    if summary.is_empty() { class.simple.clone() } else { summary }
}

fn method_name(method: &MethodDecl) -> String {
    let summary = method.doc.summary();
    if !summary.is_empty() {
        return summary;
    }
    for name in ["ApiOperation", "Operation"] {
        if let Some(ann) = method.annotations.iter().find(|a| a.is(name)) {
            let text = ann.string("value").or_else(|| ann.string("summary")).unwrap_or_default();
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    method.name.clone()
}

fn method_desc(method: &MethodDecl) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !method.doc.desc.trim().is_empty() {
        parts.push(method.doc.desc.trim().to_string());
    }
    for name in ["ApiOperation", "Operation"] {
        if let Some(ann) = method.annotations.iter().find(|a| a.is(name)) {
            let text = ann.string("notes").or_else(|| ann.string("description")).unwrap_or_default();
            if !text.trim().is_empty() {
                parts.push(text.trim().to_string());
            }
        }
    }
    parts.join("\n\n")
}

fn param_name(param: &ParamDecl, ann: Option<&Annotation>) -> String {
    if let Some(ann) = ann {
        if let Some(name) = ann.string("value").or_else(|| ann.string("name")) {
            if !name.is_empty() {
                return name;
            }
        }
        if let Some(name) = ann.value_or_path().into_iter().next() {
            if !name.is_empty() {
                return name;
            }
        }
    }
    param.name.clone()
}

fn describe_param(param: &ParamDecl, method: &MethodDecl, name: &str) -> String {
    for ann_name in ["ApiParam", "Parameter"] {
        if let Some(ann) = param.annotations.iter().find(|a| a.is(ann_name)) {
            let text = ann
                .string("value")
                .or_else(|| ann.string("description"))
                .unwrap_or_default();
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    describe_param_by_name(method, name)
}

fn describe_param_by_name(method: &MethodDecl, name: &str) -> String {
    method.doc.params.get(name).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn param_required(param: &ParamDecl, ann: Option<&Annotation>) -> bool {
    if param
        .annotations
        .iter()
        .any(|a| DEFAULT_REQUIRED_ANNOTATIONS.iter().any(|required| a.is(required)))
    {
        return true;
    }
    ann.and_then(|a| a.boolean("required")).unwrap_or(true)
}

/// `defaultValue` 里 Spring 用一个含控制字符的哨兵表示"没有默认值"。
fn default_value(ann: &Annotation) -> String {
    let raw = ann.string("defaultValue").unwrap_or_default();
    if raw.chars().any(|c| c.is_control()) {
        String::new()
    } else {
        raw.trim().to_string()
    }
}

/// 拼接并规范化路径。规则见 `docs/SPEC.md` §1.2。
pub fn join_path(class_path: &str, method_path: &str) -> String {
    normalize_path(&format!("{}/{}", class_path.trim(), method_path.trim()))
}

pub fn normalize_path(raw: &str) -> String {
    let mut filtered = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric()
            || matches!(ch, '/' | '-' | '_' | ':' | '.' | '{' | '}' | '?' | '=' | '!')
        {
            filtered.push(ch);
        } else {
            filtered.push('/');
        }
    }

    let mut collapsed = String::new();
    let mut last_slash = false;
    for ch in filtered.chars() {
        if ch == '/' {
            if !last_slash {
                collapsed.push('/');
            }
            last_slash = true;
        } else {
            collapsed.push(ch);
            last_slash = false;
        }
    }

    if collapsed.is_empty() {
        "/".to_string()
    } else {
        let trimmed = collapsed.trim_end_matches('/');
        if trimmed.is_empty() {
            "/".to_string()
        } else if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::TypeIndex;

    fn index() -> TypeIndex {
        let sources = vec![(
            "/p/com/acme/UserController.java".to_string(),
            r#"
package com.acme;

import org.springframework.web.bind.annotation.*;
import javax.validation.constraints.NotNull;

/**
 * 用户接口
 */
@RestController
@RequestMapping(path = {"/api/users", "/users"})
public class UserController extends BaseController {

    /**
     * 创建用户
     */
    @PostMapping("/create")
    public Result<User> create(@RequestBody User body) { return null; }

    @GetMapping("/{id}")
    public Result<User> get(@PathVariable("id") Long id,
                            @RequestParam(value = "verbose", required = false) boolean verbose) { return null; }

    @RequestMapping(method = RequestMethod.DELETE)
    public void remove(long id) { }

    /** 列表 */
    @GetMapping
    public java.util.List<User> list(@ModelAttribute UserQuery query) { return null; }

    @PostMapping("/upload")
    public void upload(MultipartFile file, @RequestParam("desc") String desc) { }

    public void notAnEndpoint(String x) { }
}

@RestController
@RequestMapping("/base")
class BaseController { }

class Result<T> {
    private int code;
    private T data;
}

class User {
    /** 用户名 */
    @NotNull
    private String name;
    private int age;
}

class UserQuery {
    private int page;
    private int size;
}
"#
            .to_string(),
        )];
        TypeIndex::build_from_sources(&sources)
    }

    #[test]
    fn expands_class_paths_into_multiple_docs() {
        let index = index();
        let options = SpringOptions::default();
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.UserController").unwrap();
        assert!(spring.is_controller(class));

        let docs = spring.collect(class);
        // 5 个映射方法 × 2 个类级路径 = 10；`notAnEndpoint` 没有映射注解，不算
        assert_eq!(docs.len(), 10);
        let get = docs.iter().find(|d| d.name == "get" && d.path == "/api/users/{id}").unwrap();
        assert_eq!(get.method, HttpMethod::Get);
        assert_eq!(get.controller, "UserController");
        assert_eq!(get.controller_desc, "用户接口");
    }

    #[test]
    fn infers_http_method_from_annotation_and_attribute() {
        let index = index();
        let options = SpringOptions::default();
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.UserController").unwrap();
        let docs = spring.collect(class);

        let remove = docs.iter().find(|d| d.name == "remove").unwrap();
        assert_eq!(remove.method, HttpMethod::Delete);
        assert!(remove.response.is_none(), "void 没有响应体");

        let get = docs.iter().find(|d| d.name == "get" && d.path == "/users/{id}").unwrap();
        assert_eq!(get.method, HttpMethod::Get);
    }

    #[test]
    fn classifies_parameters() {
        let index = index();
        let options = SpringOptions::default();
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.UserController").unwrap();
        let docs = spring.collect(class);

        let create = docs.iter().find(|d| d.name == "创建用户").unwrap();
        let body = create.body.as_ref().unwrap();
        assert_eq!(body.children.len(), 2);
        assert_eq!(body.children[0].name, "name");
        assert!(body.children[0].required);

        let get = docs.iter().find(|d| d.name == "get" && d.path == "/api/users/{id}").unwrap();
        assert_eq!(get.path_params.len(), 1);
        assert_eq!(get.path_params[0].name, "id");
        assert!(get.path_params[0].required);
        assert_eq!(get.query.len(), 1);
        assert_eq!(get.query[0].name, "verbose");
        assert!(!get.query[0].required);

        let upload = docs.iter().find(|d| d.name == "upload").unwrap();
        assert!(upload.is_multipart());
        assert!(upload.form.iter().any(|p| p.name == "file" && p.is_file));
        assert!(upload.query.iter().any(|p| p.name == "desc"));
    }

    #[test]
    fn expands_model_attribute_into_query_or_form() {
        let index = index();
        let options = SpringOptions::default();
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.UserController").unwrap();
        let docs = spring.collect(class);

        let list = docs.iter().find(|d| d.name == "列表").unwrap();
        let names: Vec<&str> = list.query.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["page", "size"]);
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(join_path("/api/", "/users"), "/api/users");
        assert_eq!(join_path("", "users"), "/users");
        assert_eq!(join_path("api", "users"), "/api/users");
        assert_eq!(normalize_path("/a//b"), "/a/b");
        assert_eq!(normalize_path("/a b"), "/a/b");
        assert_eq!(normalize_path(""), "/");
        assert_eq!(normalize_path("/x/{id}"), "/x/{id}");
    }

    #[test]
    fn inherits_class_mapping_from_an_interface() {
        let sources = vec![(
            "/p/com/acme/web/Ctl.java".to_string(),
            r#"
package com.acme.web;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
interface Api {}

public class Ctl implements Api {
    @GetMapping("/users")
    public String list() { return null; }
}
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let options = SpringOptions::default();
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.web.Ctl").unwrap();
        assert!(spring.is_controller(class));
        let docs = spring.collect(class);
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].path, "/api/users");
    }

    #[test]
    fn external_page_query_uses_user_shape_for_query_params() {
        let sources = vec![(
            "/p/com/acme/web/Ctl.java".to_string(),
            r#"
package com.acme.web;

import org.springframework.web.bind.annotation.*;

@RestController
public class Ctl {
    @GetMapping("/list")
    public String list(com.acme.common.PageQuery query) { return null; }
}
"#
            .to_string(),
        )];
        let (type_shapes, warnings) = TypeShapes::parse(
            r#"{
              "com.acme.common.PageQuery": {
                "fields": [
                  { "name": "pageNo", "type": "int" },
                  { "name": "pageSize", "type": "int" }
                ]
              }
            }"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        let index = TypeIndex::build_from_sources(&sources);
        let options = SpringOptions { type_shapes, ..SpringOptions::default() };
        let spring = Spring::new(&index, &options);
        let class = index.by_fqn("com.acme.web.Ctl").unwrap();
        let docs = spring.collect(class);
        let names: Vec<&str> = docs[0].query.iter().map(|param| param.name.as_str()).collect();
        assert_eq!(names, vec!["pageNo", "pageSize"]);
    }
}
