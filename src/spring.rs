//! Spring MVC 注解 → `ApiDoc`。
//!
//! 规则见 `docs/SPEC.md` §1；这里的实现刻意保持"只看声明"，不做类型推断。

use std::collections::BTreeMap;

use crate::constant;
use crate::java::index::Hit;
use crate::java::parser::{ClassInfo, ClassKind, MethodDecl, ParamDecl};
use crate::java::TypeIndex;
use crate::model::{Annotation, ApiDoc, ArgValue, Field, HttpMethod, Kind, Param, TypeRef};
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

/// 一个待导出的方法：方法声明、映射注解、注解所属类、类型解析上下文。
struct MappedMethod<'a> {
    method: &'a MethodDecl,
    mapping: Annotation,
    mapping_owner: &'a ClassInfo,
    type_context: &'a ClassInfo,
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

    /// 把一个 Controller 拆成若干接口（类级路径 × 方法级路径 × 动词）。
    pub fn collect(&self, class: &ClassInfo) -> Vec<ApiDoc> {
        self.collect_with_warnings(class).0
    }

    /// 同 collect，但把常量/路径解析问题带出来，供调用方记日志。
    pub fn collect_with_warnings(&self, class: &ClassInfo) -> (Vec<ApiDoc>, Vec<String>) {
        let controller_desc = controller_desc(class);
        let mut warnings = Vec::new();
        let class_mapping = class_mapping(self.index, class);

        let mut class_paths = vec![String::new()];
        if let Some((mapping, owner)) = &class_mapping {
            match self.resolve_paths(mapping, *owner) {
                Ok(paths) if !paths.is_empty() => class_paths = paths,
                Ok(_) => {}
                Err(error) => {
                    warnings.push(format!("{}: {error}", class.simple));
                    return (Vec::new(), warnings);
                }
            }
        }

        let mut docs = Vec::new();
        for mapped in self.mapped_methods(class, &mut warnings) {
            let MappedMethod { method, mapping, mapping_owner, type_context } = mapped;

            let method_paths = match self.resolve_paths(&mapping, mapping_owner) {
                Ok(paths) if !paths.is_empty() => paths,
                Ok(_) => vec![String::new()],
                Err(error) => {
                    warnings.push(format!("{}.{}: {error}", class.simple, method.name));
                    continue;
                }
            };
            let methods = http_methods(&mapping, class_mapping.as_ref().map(|(mapping, _)| mapping));

            for class_path in &class_paths {
                for method_path in &method_paths {
                    let path = match combine_paths(class_path, method_path) {
                        Ok(path) => path,
                        Err(error) => {
                            warnings.push(format!("{}.{}: {error}", class.simple, method.name));
                            continue;
                        }
                    };
                    for http_method in &methods {
                        let mut doc = ApiDoc {
                            controller: class.simple.clone(),
                            controller_desc: controller_desc.clone(),
                            name: method_name(method),
                            desc: method_desc(method),
                            path: path.clone(),
                            method: *http_method,
                            source_file: type_context.file.clone(),
                            source_line: method.line_start,
                            source_line_end: method.line_end,
                            ..ApiDoc::default()
                        };
                        self.fill_params(type_context, method, &mut doc);
                        doc.response = self.response_of(type_context, method);
                        docs.push(doc);
                    }
                }
            }
        }
        (docs, warnings)
    }

    /// 收集 Controller 自身 + 父类/接口上带映射的方法。
    ///
    /// 覆盖规则：自身映射优先；无映射的 override 继承祖先映射；没有 override 时直接继承祖先方法。
    fn mapped_methods<'b>(
        &self,
        class: &'b ClassInfo,
        warnings: &mut Vec<String>,
    ) -> Vec<MappedMethod<'b>>
    where
        'a: 'b,
    {
        let mut out: Vec<MappedMethod<'b>> = Vec::new();

        for method in &class.methods {
            if method.ret.is_none() {
                continue;
            }
            if let Some(mapping) = method_mapping(method, class, self.index) {
                out.push(MappedMethod {
                    method,
                    mapping,
                    mapping_owner: class,
                    type_context: class,
                });
            }
        }

        for ancestor in self
            .index
            .class_chain(class)
            .into_iter()
            .filter(|node| !std::ptr::eq(*node, class))
        {
            for method in &ancestor.methods {
                if method.ret.is_none() {
                    continue;
                }
                let Some(mapping) = method_mapping(method, ancestor, self.index) else { continue };

                if let Some(own) = class
                    .methods
                    .iter()
                    .find(|own| own.ret.is_some() && same_signature(own, method))
                    .or_else(|| unique_arity_candidate(class, method))
                {
                    if method_mapping(own, class, self.index).is_some() {
                        continue;
                    }
                    if let Some(existing) = out.iter().find(|mapped| same_signature(mapped.method, own)) {
                        if !std::ptr::eq(existing.mapping_owner, class) {
                            warn_duplicate_mapping(warnings, class, method, existing.mapping_owner);
                        }
                        continue;
                    }
                    out.push(MappedMethod {
                        method: own,
                        mapping,
                        mapping_owner: ancestor,
                        type_context: class,
                    });
                    continue;
                }

                if let Some(existing) = out.iter().find(|mapped| same_signature(mapped.method, method)) {
                    if !std::ptr::eq(existing.mapping_owner, ancestor) {
                        warn_duplicate_mapping(warnings, class, method, existing.mapping_owner);
                    }
                    continue;
                }
                out.push(MappedMethod {
                    method,
                    mapping,
                    mapping_owner: ancestor,
                    type_context: ancestor,
                });
            }
        }
        out
    }

    fn resolve_paths(&self, annotation: &Annotation, owner: &ClassInfo) -> Result<Vec<String>, String> {
        let mut paths = Vec::new();
        for value in annotation.value_or_path_values() {
            self.resolve_path_value(value, owner, &mut paths)?;
        }
        Ok(paths)
    }

    fn resolve_path_value(
        &self,
        value: &ArgValue,
        owner: &ClassInfo,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        match value {
            ArgValue::Array(items) => {
                for item in items {
                    self.resolve_path_value(item, owner, out)?;
                }
                Ok(())
            }
            ArgValue::Str(value) => {
                out.push(value.clone());
                Ok(())
            }
            ArgValue::Raw(raw) | ArgValue::Enum(raw) => {
                out.push(constant::resolve(raw, owner, self.index)?);
                Ok(())
            }
            other => Err(format!("不支持的路径表达式：{other:?}")),
        }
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
                kind: param_kind(&param.ty),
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
                kind: param_kind(&param.ty),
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
                    kind: Kind::String,
                    is_file: true,
                });
                return;
            }
            doc.query.push(Param {
                name: name.clone(),
                value: default_value(ann),
                desc: describe_param(param, method, &name),
                required: param_required(param, Some(ann)),
                kind: param_kind(&param.ty),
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
                kind: Kind::String,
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
                kind: Kind::String,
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
                kind: param_kind(&param.ty),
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
                kind: field.kind.clone(),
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

fn class_mapping<'a, 'b>(
    index: &'a TypeIndex,
    class: &'b ClassInfo,
) -> Option<(Annotation, &'b ClassInfo)>
where
    'a: 'b,
{
    index.class_chain(class).into_iter().find_map(|node| {
        node.annotations.iter().find_map(|annotation| {
            resolve_mapping_annotation(annotation, node, index).map(|mapping| (mapping, node))
        })
    })
}

fn method_mapping(method: &MethodDecl, from: &ClassInfo, index: &TypeIndex) -> Option<Annotation> {
    method
        .annotations
        .iter()
        .find_map(|annotation| resolve_mapping_annotation(annotation, from, index))
}

/// 把直接映射注解或自定义组合注解解析成一份 Spring 映射注解。
fn resolve_mapping_annotation(
    annotation: &Annotation,
    from: &ClassInfo,
    index: &TypeIndex,
) -> Option<Annotation> {
    resolve_mapping_annotation_inner(annotation, from, index, 0, &mut Vec::new())
}

fn resolve_mapping_annotation_inner(
    annotation: &Annotation,
    from: &ClassInfo,
    index: &TypeIndex,
    depth: usize,
    seen: &mut Vec<String>,
) -> Option<Annotation> {
    if MAPPING_ANNOTATIONS.contains(&annotation.simple_name()) {
        return Some(annotation.clone());
    }
    if depth >= 3 {
        return None;
    }

    let decl = find_annotation_decl(annotation, from, index)?;
    if seen.iter().any(|fqn| fqn == &decl.fqn) {
        return None;
    }
    seen.push(decl.fqn.clone());
    let meta = decl
        .annotations
        .iter()
        .find_map(|candidate| resolve_mapping_annotation_inner(candidate, decl, index, depth + 1, seen));
    seen.pop();

    let mut resolved = meta?;
    // 元注解里的路径常量属于“注解声明所在文件”，不能拿使用处 Controller 的作用域解析。
    resolve_meta_paths(&mut resolved, decl, index)?;
    let aliases = alias_map(decl);
    apply_use_site(&mut resolved, annotation, &aliases);
    Some(resolved)
}

fn find_annotation_decl<'a>(
    annotation: &Annotation,
    from: &ClassInfo,
    index: &'a TypeIndex,
) -> Option<&'a ClassInfo> {
    match index.resolve(&TypeRef::named(annotation.name.as_str()), Some(from)) {
        Hit::Exact(class) if class.kind == ClassKind::Annotation => Some(class),
        _ => None,
    }
}

/// 自定义注解元素 -> @RequestMapping 属性。只支持显式指向 RequestMapping 的 @AliasFor。
fn alias_map(decl: &ClassInfo) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
    for element in &decl.methods {
        let Some(alias) = element.annotations.iter().find(|annotation| annotation.is("AliasFor")) else {
            continue;
        };
        if !alias_targets_request_mapping(alias) {
            continue;
        }
        let attribute = alias
            .string("attribute")
            .or_else(|| alias.string("value"))
            .or_else(|| alias.positional().and_then(ArgValue::as_str).map(str::to_string))
            .unwrap_or_else(|| element.name.clone());
        aliases.insert(element.name.clone(), attribute);
    }
    aliases
}

fn alias_targets_request_mapping(alias: &Annotation) -> bool {
    let Some(target) = alias.arg("annotation").and_then(ArgValue::as_str) else {
        return false;
    };
    let target = target.trim().trim_end_matches(".class");
    target.rsplit('.').next() == Some("RequestMapping")
}

fn apply_use_site(resolved: &mut Annotation, use_site: &Annotation, aliases: &BTreeMap<String, String>) {
    for (key, value) in &use_site.args {
        let local = key.as_deref().unwrap_or("value");
        let target = aliases.get(local).map(String::as_str).unwrap_or(local);
        set_arg(resolved, target, value.clone());
    }
}

fn resolve_meta_paths(mapping: &mut Annotation, owner: &ClassInfo, index: &TypeIndex) -> Option<()> {
    for (key, value) in &mut mapping.args {
        if matches!(key.as_deref(), Some("value") | Some("path") | None) {
            *value = resolve_meta_path_value(value, owner, index)?;
        }
    }
    Some(())
}

fn resolve_meta_path_value(value: &ArgValue, owner: &ClassInfo, index: &TypeIndex) -> Option<ArgValue> {
    match value {
        ArgValue::Array(items) => {
            let items = items
                .iter()
                .map(|item| resolve_meta_path_value(item, owner, index))
                .collect::<Option<Vec<_>>>()?;
            Some(ArgValue::Array(items))
        }
        ArgValue::Str(value) => Some(ArgValue::Str(value.clone())),
        ArgValue::Raw(raw) | ArgValue::Enum(raw) => {
            constant::resolve(raw, owner, index).ok().map(ArgValue::Str)
        }
        _ => None,
    }
}

fn set_arg(annotation: &mut Annotation, key: &str, value: ArgValue) {
    annotation.args.retain(|(name, _)| name.as_deref() != Some(key));
    annotation.args.push((Some(key.to_string()), value));
}

fn same_signature(left: &MethodDecl, right: &MethodDecl) -> bool {
    left.name == right.name
        && left.params.len() == right.params.len()
        && left.params.iter().zip(&right.params).all(|(left, right)| {
            left.ty.simple_name() == right.ty.simple_name() && left.ty.dims == right.ty.dims
        })
}

/// 泛型接口方法和实现方法类型名可能不同；只在候选唯一时按「名字 + 参数个数」兜底。
fn unique_arity_candidate<'a>(class: &'a ClassInfo, method: &MethodDecl) -> Option<&'a MethodDecl> {
    let mut found = None;
    for candidate in &class.methods {
        if candidate.ret.is_some()
            && candidate.name == method.name
            && candidate.params.len() == method.params.len()
            && candidate
                .params
                .iter()
                .zip(&method.params)
                .all(|(left, right)| left.ty.dims == right.ty.dims)
        {
            if found.is_some() {
                return None;
            }
            found = Some(candidate);
        }
    }
    found
}

fn warn_duplicate_mapping(
    warnings: &mut Vec<String>,
    class: &ClassInfo,
    method: &MethodDecl,
    used: &ClassInfo,
) {
    let message = format!(
        "{}.{}: 多个父类/接口声明了同名映射，使用 {} 的声明",
        class.simple, method.name, used.simple
    );
    if !warnings.iter().any(|warning| warning == &message) {
        warnings.push(message);
    }
}

fn http_methods(mapping: &Annotation, class_mapping: Option<&Annotation>) -> Vec<HttpMethod> {
    let mut methods = Vec::new();
    if let Some(class_mapping) = class_mapping {
        push_methods(&mut methods, class_mapping);
    }
    if let Some(method) = fixed_verb(mapping.simple_name()) {
        push_method(&mut methods, method);
    }
    push_methods(&mut methods, mapping);
    if methods.is_empty() {
        methods.push(HttpMethod::Post);
    }
    methods
}

fn fixed_verb(name: &str) -> Option<HttpMethod> {
    match name {
        "GetMapping" => Some(HttpMethod::Get),
        "PostMapping" => Some(HttpMethod::Post),
        "PutMapping" => Some(HttpMethod::Put),
        "DeleteMapping" => Some(HttpMethod::Delete),
        "PatchMapping" => Some(HttpMethod::Patch),
        _ => None,
    }
}

fn push_methods(out: &mut Vec<HttpMethod>, annotation: &Annotation) {
    for raw in annotation.strings("method") {
        if let Some(method) = HttpMethod::parse(&raw) {
            push_method(out, method);
        }
    }
}

fn push_method(out: &mut Vec<HttpMethod>, method: HttpMethod) {
    if !out.contains(&method) {
        out.push(method);
    }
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

fn param_kind(ty: &TypeRef) -> Kind {
    if ty.dims > 0 {
        return Kind::Array(Box::new(scalar_kind(ty)));
    }
    match ty.simple_name() {
        "Optional" => ty
            .args
            .first()
            .and_then(|arg| arg.as_type())
            .map(param_kind)
            .unwrap_or(Kind::String),
        "List" | "Set" | "Collection" | "Iterable" | "ArrayList" | "LinkedList" | "HashSet" => {
            let inner = ty.args.first().and_then(|arg| arg.as_type()).map(param_kind).unwrap_or(Kind::String);
            Kind::Array(Box::new(inner))
        }
        _ => scalar_kind(ty),
    }
}

fn scalar_kind(ty: &TypeRef) -> Kind {
    match ty.simple_name() {
        "byte" | "short" | "int" | "Byte" | "Short" | "Integer" => Kind::Int,
        "long" | "Long" => Kind::Long,
        "float" | "double" | "Float" | "Double" | "BigDecimal" => Kind::Number,
        "boolean" | "Boolean" => Kind::Boolean,
        "Map" | "HashMap" | "LinkedHashMap" => Kind::Map,
        "Object" => Kind::Object,
        _ => Kind::String,
    }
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
    combine_paths(class_path, method_path)
        .unwrap_or_else(|_| normalize_path(&format!("{}/{}", class_path.trim(), method_path.trim())))
}

/// 按 Spring PathPattern 的常见规则合并类路径与方法路径。
///
/// 先只保证不破坏字符，再处理 catch-all 前缀。扩展名模式（如 `/*.html`）不在本版范围。
pub fn combine_paths(class_path: &str, method_path: &str) -> Result<String, String> {
    let class_path = normalize_path(class_path);
    let method_path = normalize_path(method_path);
    validate_pattern(&class_path)?;
    validate_pattern(&method_path)?;

    if class_path == "/" && method_path == "/" {
        return Ok("/".to_string());
    }
    if class_path == "/" {
        return Ok(method_path);
    }
    if method_path == "/" {
        return Ok(class_path);
    }
    if class_path.ends_with("/**") {
        let prefix = class_path.trim_end_matches("/**");
        if prefix.is_empty() {
            return Err(format!("无法合并 catch-all 路径：{class_path} 和 {method_path}"));
        }
        return Ok(normalize_path(&format!("{prefix}/{method_path}")));
    }
    if class_path.ends_with("/*") {
        let prefix = class_path.trim_end_matches("/*");
        if prefix.is_empty() {
            return Err(format!("无法合并路径：{class_path} 和 {method_path}"));
        }
        return Ok(normalize_path(&format!("{prefix}/{method_path}")));
    }
    if class_path.contains("{*") {
        return Err(format!("暂不支持合并 catch-all 路径变量：{class_path} 和 {method_path}"));
    }
    Ok(normalize_path(&format!("{class_path}/{method_path}")))
}

fn has_extension_pattern(path: &str) -> bool {
    let mut depth = 0i32;
    for (offset, ch) in path.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth -= 1,
            '*' if depth == 0 && path[offset..].starts_with("*.") => return true,
            _ => {}
        }
    }
    false
}

fn validate_pattern(path: &str) -> Result<(), String> {
    if has_extension_pattern(path) {
        return Err(format!("暂不支持扩展名路径：{path}"));
    }
    if let Some(index) = path.find("**") {
        if index + 2 != path.len() {
            return Err(format!("非法的 catch-all 路径：{path}"));
        }
    }
    if let Some(start) = path.find("{*") {
        let Some(end) = path[start..].find('}') else {
            return Err(format!("非法的 catch-all 路径：{path}"));
        };
        if start + end + 1 != path.len() {
            return Err(format!("非法的 catch-all 路径：{path}"));
        }
    }
    Ok(())
}

/// 只做斜杠规范化，保留 `*`、`{}`、正则和空格等字符。
pub fn normalize_path(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return "/".to_string();
    }

    let mut collapsed = String::new();
    let mut last_slash = false;
    for ch in raw.chars() {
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

    let trimmed = collapsed.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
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
        assert_eq!(normalize_path("/a b"), "/a b", "不再把空格替换成斜杠");
        assert_eq!(normalize_path(""), "/");
        assert_eq!(normalize_path("/x/{id}"), "/x/{id}");
        assert_eq!(normalize_path("/x/{id:[0-9]+}"), "/x/{id:[0-9]+}");
        assert_eq!(combine_paths("/api/**", "/users").unwrap(), "/api/users");
        assert_eq!(combine_paths("/api/*", "/users").unwrap(), "/api/users");
        assert_eq!(combine_paths("/api", "/files/{*path}").unwrap(), "/api/files/{*path}");
        assert!(combine_paths("/**", "/users").is_err(), "根 catch-all 无法再拼方法路径");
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
