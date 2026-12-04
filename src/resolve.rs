//! 类型引用 → 字段树。
//!
//! 负责四件事：
//! 1. 内建类型映射（`int` → `Kind::Int`，`Date` → `Kind::String`…）
//! 2. 容器/包装拆解（`List<T>`、`Optional<T>`、`ResponseEntity<T>`、`Flux<T>`）
//! 3. 项目内类展开（字段、继承、枚举值、描述、必填）
//! 4. 泛型替换 + 深度上限 + 循环引用截断

use std::collections::{HashMap, HashSet};

use crate::java::index::Hit;
use crate::java::parser::{ClassInfo, ClassKind, FieldDecl};
use crate::java::TypeIndex;
use crate::model::{Field, Kind, TypeArg, TypeRef};
use crate::type_shape::{self, TypeShapes};

/// 类型参数到具体类型的映射：`Page<User>` 展开 `T` 字段时用。
pub type Subst = HashMap<String, TypeRef>;

/// 默认视为"必填"的注解（不含 `@`）。
pub const DEFAULT_REQUIRED_ANNOTATIONS: [&str; 4] = ["NotNull", "NotBlank", "NotEmpty", "NonNull"];

pub struct Resolver<'a> {
    pub index: &'a TypeIndex,
    pub max_depth: usize,
    pub required_annotations: Vec<String>,
    shapes: TypeShapes,
}

impl<'a> Resolver<'a> {
    pub fn new(index: &'a TypeIndex, max_depth: usize) -> Self {
        Self::with_shapes(index, max_depth, TypeShapes::default())
    }

    pub fn with_shapes(index: &'a TypeIndex, max_depth: usize, shapes: TypeShapes) -> Self {
        Resolver {
            index,
            max_depth: max_depth.max(1),
            required_annotations: DEFAULT_REQUIRED_ANNOTATIONS.iter().map(|s| s.to_string()).collect(),
            shapes,
        }
    }

    /// 把类型建成一棵字段树；顶层节点的 `name` 为空。
    pub fn build(&self, ty: &TypeRef, from: &ClassInfo) -> Field {
        self.build_named("", ty, from, &Subst::new(), 0, &mut Vec::new())
    }

    /// 把复合对象摊平成字段列表（用于 `@ModelAttribute` / 无注解参数的 query、form 展开）。
    pub fn fields_of(&self, ty: &TypeRef, from: &ClassInfo) -> Vec<Field> {
        let built = self.build(ty, from);
        built.children
    }

    /// 构造泛型实参的字段树；用户配置里的 `T` / `T[]` 用它。
    fn element_of(&self, ty: &TypeRef, from: &ClassInfo, depth: usize, stack: &mut Vec<String>) -> Field {
        ty.args
            .first()
            .and_then(TypeArg::as_type)
            .map(|element| self.build_named("", element, from, &Subst::new(), depth, stack))
            .unwrap_or_else(|| Field::new("", Kind::Unknown))
    }

    fn build_named(
        &self,
        name: &str,
        ty: &TypeRef,
        from: &ClassInfo,
        subst: &Subst,
        depth: usize,
        stack: &mut Vec<String>,
    ) -> Field {
        let ty = substitute(ty, subst);
        let simple = ty.simple_name().to_string();

        // 数组
        if ty.dims > 0 {
            let mut inner = ty.clone();
            inner.dims -= 1;
            let element = self.build_named("", &inner, from, &Subst::new(), depth, stack);
            let mut field = Field::new(name, Kind::Array(Box::new(element.kind.clone())));
            field.children = element.children;
            field.enum_values = element.enum_values;
            return field;
        }

        // 内建类型
        if let Some(kind) = builtin_kind(&simple) {
            return Field::new(name, kind);
        }

        // Optional / AtomicReference：直接看里面的类型
        if simple == "Optional" || simple == "AtomicReference" {
            return match first_type_arg(&ty) {
                Some(inner) => self.build_named(name, &inner, from, &Subst::new(), depth, stack),
                None => Field::new(name, Kind::Unknown),
            };
        }

        // ResponseEntity<T> / HttpEntity<T> / Mono<T> …：拆包装
        if unwrappable(&simple) {
            return match first_type_arg(&ty) {
                Some(inner) => self.build_named(name, &inner, from, &Subst::new(), depth, stack),
                None => Field::new(name, Kind::Object),
            };
        }

        // Flux<T> → 数组
        if simple == "Flux" {
            return self.build_collection(name, &ty, from, depth, stack);
        }

        if is_collection(&simple) {
            return self.build_collection(name, &ty, from, depth, stack);
        }

        if is_map(&simple) {
            return Field::new(name, Kind::Map);
        }

        // 项目内的类
        let class = match self.index.resolve(&ty, Some(from)) {
            Hit::Exact(class) => Some(class),
            // 只按简单名猜到的：有多个同名候选就不猜（猜错等于把别的类的字段贴过来）。
            Hit::Fallback(class) => {
                if self.index.is_ambiguous(&simple) {
                    None
                } else {
                    Some(class)
                }
            }
            // 名字被显式 import 指向项目外的类，或压根没有线索。
            Hit::External | Hit::Missing => None,
        };

        if let Some(class) = class {
            if class.kind == ClassKind::Enum {
                let values = class.enum_values.clone();
                let desc = class.doc.summary();
                let mut field = Field::new(name, Kind::String).with_enum(values);
                field.desc = desc;
                return field;
            }
            // 接口只描述行为，字段（常量）不属于 JSON 结构；按 SPEC §2.2 不展开。
            if class.kind == ClassKind::Interface {
                let mut field = Field::new(name, Kind::Object);
                field.desc = class.doc.summary();
                return field;
            }
            if depth >= self.max_depth || stack.iter().any(|fqn| *fqn == class.fqn) {
                let mut field = Field::new(name, Kind::Object);
                field.desc = class.doc.summary();
                return field;
            }
            let mut inner_subst = Subst::new();
            for (param, arg) in class.type_params.iter().zip(ty.args.iter()) {
                if let Some(concrete) = arg.as_type() {
                    inner_subst.insert(param.clone(), concrete.clone());
                }
            }
            stack.push(class.fqn.clone());
            let children = self.class_fields(class, &inner_subst, from, depth, stack);
            stack.pop();
            let mut field = Field::object(name, children);
            field.desc = class.doc.summary();
            return field;
        }

        // 第三方分页容器 + 用户配置的外部类型。
        let builtin = type_shape::detect(&ty, from);
        let user_matched = self.shapes.has_match(&ty, from);
        if builtin.is_some() || user_matched {
            let element = self.element_of(&ty, from, depth, stack);
            let user_fields =
                if user_matched { self.shapes.build_matched(&ty, from, &element) } else { None };

            match (builtin, user_fields) {
                (Some(shape), Some(user_fields)) => {
                    if shape == type_shape::TypeShape::ElementArray {
                        return Field::object(name, user_fields);
                    }
                    let mut field = type_shape::build(shape, name, &element);
                    field.children = type_shape::merge_fields(field.children, user_fields);
                    return field;
                }
                (Some(shape), None) => return type_shape::build(shape, name, &element),
                (None, Some(user_fields)) => return Field::object(name, user_fields),
                (None, None) => {}
            }
        }

        Field::new(name, Kind::Unknown)
    }

    fn build_collection(
        &self,
        name: &str,
        ty: &TypeRef,
        from: &ClassInfo,
        depth: usize,
        stack: &mut Vec<String>,
    ) -> Field {
        match first_type_arg(ty) {
            Some(element) => {
                let built = self.build_named("", &element, from, &Subst::new(), depth, stack);
                let mut field = Field::new(name, Kind::Array(Box::new(built.kind.clone())));
                field.children = built.children;
                field.enum_values = built.enum_values;
                field
            }
            None => Field::new(name, Kind::Array(Box::new(Kind::Unknown))),
        }
    }

    /// 展开一个类的字段：父类在前，子类覆盖同名；跳过 static/transient/被忽略的。
    fn class_fields(
        &self,
        class: &ClassInfo,
        subst: &Subst,
        from: &ClassInfo,
        depth: usize,
        stack: &mut Vec<String>,
    ) -> Vec<Field> {
        let mut out: Vec<Field> = Vec::new();

        for parent_ref in &class.extends {
            let parent_ty = substitute(parent_ref, subst);
            let Some(parent) = self.index.find(&parent_ty, Some(class)) else {
                // 外部父类没有源码，但用户可以为它配置字段。
                if self.shapes.has_match(&parent_ty, class) {
                    let element = self.element_of(&parent_ty, class, depth, stack);
                    if let Some(extra) = self.shapes.build_matched(&parent_ty, class, &element) {
                        out.extend(extra);
                    }
                }
                continue;
            };
            if parent.fqn == class.fqn || stack.iter().any(|fqn| *fqn == parent.fqn) {
                continue;
            }
            let mut parent_subst = Subst::new();
            for (param, arg) in parent.type_params.iter().zip(parent_ty.args.iter()) {
                if let Some(concrete) = arg.as_type() {
                    parent_subst.insert(param.clone(), concrete.clone());
                }
            }
            let mut parent_stack = stack.clone();
            out.extend(self.class_fields(parent, &parent_subst, from, depth, &mut parent_stack));
        }

        for field in &class.fields {
            if field.is_static || field.is_transient || ignored(field) {
                continue;
            }
            let mut built = self.build_named(&json_name(field), &field.ty, class, subst, depth + 1, stack);
            // record 组件的说明写在类级 Javadoc 的 @param 里，字段本身没有文档。
            let mut desc = describe_field(field);
            if class.kind == ClassKind::Record && desc.trim().is_empty() {
                desc = class.doc.params.get(&field.name).map(|text| text.trim().to_string()).unwrap_or_default();
            }
            if !desc.is_empty() {
                built.desc = desc;
            }
            built.required = is_required(field, &self.required_annotations);
            out.push(built);
        }

        // 同名只留最后出现的那个（子类覆盖父类），顺序保持父类在前
        let mut seen: HashSet<String> = HashSet::new();
        let mut deduped: Vec<Field> = Vec::new();
        for field in out.into_iter().rev() {
            if seen.insert(field.name.clone()) {
                deduped.push(field);
            }
        }
        deduped.reverse();

        // 项目内类的用户配置：按字段名合并，用户字段覆盖同名，其他解析字段保留。
        let element = class
            .type_params
            .first()
            .and_then(|param| subst.get(param))
            .map(|ty| self.build_named("", ty, class, &Subst::new(), depth, stack))
            .unwrap_or_else(|| Field::new("", Kind::Unknown));
        if let Some(extra) = self.shapes.build_matched_for_class(&class.fqn, &class.simple, &element) {
            return type_shape::merge_fields(deduped, extra);
        }
        deduped
    }
}

/// 泛型替换：把类型参数换成实参；`T[]` 这种带维度的也处理。
pub fn substitute(ty: &TypeRef, subst: &Subst) -> TypeRef {
    if let Some(replacement) = subst.get(&ty.name) {
        if ty.args.is_empty() {
            let mut out = replacement.clone();
            out.dims = out.dims.saturating_add(ty.dims);
            return out;
        }
    }
    let args = ty
        .args
        .iter()
        .map(|arg| match arg {
            TypeArg::Type(inner) => TypeArg::Type(substitute(inner, subst)),
            TypeArg::Wildcard(Some(inner)) => TypeArg::Wildcard(Some(substitute(inner, subst))),
            other => other.clone(),
        })
        .collect();
    TypeRef { name: ty.name.clone(), args, dims: ty.dims }
}

fn first_type_arg(ty: &TypeRef) -> Option<TypeRef> {
    ty.args.first().and_then(|arg| arg.as_type().cloned())
}

/// 内建类型 → JSON 类型。返回 `None` 表示"可能是项目里的类"。
pub fn builtin_kind(simple: &str) -> Option<Kind> {
    Some(match simple {
        "byte" | "short" | "int" | "char" | "Integer" | "Short" | "Byte" | "Character" | "AtomicInteger" => Kind::Int,
        "long" | "Long" | "AtomicLong" | "BigInteger" => Kind::Long,
        "float" | "double" | "Float" | "Double" | "BigDecimal" | "Number" => Kind::Number,
        "boolean" | "Boolean" | "AtomicBoolean" => Kind::Boolean,
        "String" | "CharSequence" | "StringBuilder" | "UUID" | "Date" | "LocalDate" | "LocalDateTime" | "LocalTime"
        | "Instant" | "Timestamp" | "ObjectId" | "URI" | "URL" => Kind::String,
        "void" | "Void" => Kind::Object,
        _ => return None,
    })
}

fn is_collection(simple: &str) -> bool {
    matches!(
        simple,
        "List"
            | "Set"
            | "Collection"
            | "Iterable"
            | "ArrayList"
            | "LinkedList"
            | "HashSet"
            | "TreeSet"
            | "LinkedHashSet"
            | "Queue"
            | "Deque"
            | "ArrayDeque"
    )
}

fn is_map(simple: &str) -> bool {
    matches!(simple, "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap" | "Properties")
}

fn unwrappable(simple: &str) -> bool {
    matches!(
        simple,
        "ResponseEntity" | "HttpEntity" | "RequestEntity" | "DeferredResult" | "Callable" | "Mono"
            | "CompletionStage" | "CompletableFuture" | "WebAsyncTask"
    )
}

/// 参数类型是否是简单类型（不含泛型集合/自定义类）。
pub fn is_simple_type(ty: &TypeRef) -> bool {
    ty.dims == 0 && builtin_kind(ty.simple_name()).is_some()
}

/// 是否是文件上传参数。
pub fn is_file_type(ty: &TypeRef) -> bool {
    matches!(ty.simple_name(), "MultipartFile" | "Part")
}

fn json_name(field: &FieldDecl) -> String {
    for name in ["JsonProperty", "SerializedName"] {
        if let Some(ann) = field.annotations.iter().find(|a| a.is(name)) {
            // `@JsonProperty("x")` / `@SerializedName("x")` 都是位置参数，不只是 value=。
            if let Some(value) = ann.value_or_path().into_iter().next() {
                if !value.is_empty() {
                    return value;
                }
            }
        }
    }
    field.name.clone()
}

fn describe_field(field: &FieldDecl) -> String {
    for name in ["ApiModelProperty", "Schema"] {
        if let Some(ann) = field.annotations.iter().find(|a| a.is(name)) {
            let text = ann
                .string("notes")
                .or_else(|| ann.string("value"))
                .or_else(|| ann.string("description"))
                .unwrap_or_default();
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    field.doc.summary()
}

fn ignored(field: &FieldDecl) -> bool {
    field.annotations.iter().any(|a| {
        a.is("JsonIgnore")
            || a.is("JsonBackReference")
            || a.is("Transient")
            || a.boolean("hidden") == Some(true)
    })
}

fn is_required(field: &FieldDecl, required_annotations: &[String]) -> bool {
    if field.annotations.iter().any(|a| required_annotations.iter().any(|r| a.is(r))) {
        return true;
    }
    // @ApiModelProperty(required = true) / @Schema(required = true) / @JsonProperty(required = true)
    field.annotations.iter().any(|a| a.boolean("required") == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::TypeIndex;

    fn index() -> TypeIndex {
        let sources = vec![(
            "/p/com/acme/Model.java".to_string(),
            r#"
package com.acme;

import java.util.List;
import java.util.Map;
import javax.validation.constraints.NotNull;

public class Model {
    /** 用户 id */
    @NotNull
    private long id;
    private String name;
    @JsonIgnore
    private String secret;
    private static final int CONST = 1;
    private transient int cache;
    private Status status;
    private List<Tag> tags;
    private Map<String, Object> extra;
    private Model child;
    private Page<Item> page;
}

enum Status { ACTIVE, INACTIVE }

class Tag { private String label; }

class Item { private String sku; }

class Page<T> {
    private long total;
    private List<T> records;
}
"#
            .to_string(),
        )];
        TypeIndex::build_from_sources(&sources)
    }

    fn model<'a>(index: &'a TypeIndex) -> &'a ClassInfo {
        index.by_fqn("com.acme.Model").unwrap()
    }

    #[test]
    fn maps_primitives_and_skips_ignored_fields() {
        let index = index();
        let resolver = Resolver::new(&index, 10);
        let class = model(&index);
        let tree = resolver.build(&TypeRef::named("Model"), class);
        let names: Vec<&str> = tree.children.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"id"));
        assert!(!names.contains(&"secret"), "@JsonIgnore 应被跳过");
        assert!(!names.contains(&"CONST"), "static 应被跳过");
        assert!(!names.contains(&"cache"), "transient 应被跳过");

        let id = tree.children.iter().find(|f| f.name == "id").unwrap();
        assert_eq!(id.kind, Kind::Long);
        assert!(id.required);
        assert_eq!(id.desc, "用户 id");
    }

    #[test]
    fn expands_enum_collections_and_maps() {
        let index = index();
        let resolver = Resolver::new(&index, 10);
        let class = model(&index);
        let tree = resolver.build(&TypeRef::named("Model"), class);

        let status = tree.children.iter().find(|f| f.name == "status").unwrap();
        assert_eq!(status.kind, Kind::String);
        assert_eq!(status.enum_values, vec!["ACTIVE".to_string(), "INACTIVE".to_string()]);

        let tags = tree.children.iter().find(|f| f.name == "tags").unwrap();
        assert_eq!(tags.kind.label(), "object[]");
        assert_eq!(tags.children[0].name, "label");

        let extra = tree.children.iter().find(|f| f.name == "extra").unwrap();
        assert_eq!(extra.kind, Kind::Map);
    }

    #[test]
    fn cuts_cycles_and_respects_max_depth() {
        let index = index();
        let class = model(&index);

        // 循环引用：Model.child 指向 Model 自己
        let resolver = Resolver::new(&index, 10);
        let tree = resolver.build(&TypeRef::named("Model"), class);
        let child = tree.children.iter().find(|f| f.name == "child").unwrap();
        assert!(child.children.is_empty(), "循环引用要截断");

        // 深度上限 1：第一层字段里的对象不再展开，枚举不受影响
        let shallow = Resolver::new(&index, 1);
        let tree = shallow.build(&TypeRef::named("Model"), class);
        let status = tree.children.iter().find(|f| f.name == "status").unwrap();
        assert_eq!(status.kind, Kind::String, "枚举只输出字符串，与深度无关");
        let tags = tree.children.iter().find(|f| f.name == "tags").unwrap();
        assert!(tags.children.is_empty(), "超过深度上限不展开");
    }

    #[test]
    fn substitutes_generic_arguments() {
        let index = index();
        let resolver = Resolver::new(&index, 10);
        let class = model(&index);
        let tree = resolver.build(&TypeRef::named("Model"), class);

        let page = tree.children.iter().find(|f| f.name == "page").unwrap();
        let records = page.children.iter().find(|f| f.name == "records").unwrap();
        assert_eq!(records.kind.label(), "object[]");
        assert_eq!(records.children[0].name, "sku", "Page<T> 的 T 应替换成 Item");
    }

    #[test]
    fn unwraps_response_entity_and_collections() {
        let index = index();
        let resolver = Resolver::new(&index, 10);
        let class = model(&index);

        let unwrapped = resolver.build(&wrap("Item"), class);
        assert_eq!(unwrapped.children[0].name, "sku");

        let list = resolver.build(&list_of(TypeRef::named("Item")), class);
        assert_eq!(list.kind.label(), "object[]");
        assert_eq!(list.children[0].name, "sku");
    }

    fn wrap(inner: &str) -> TypeRef {
        TypeRef { name: "ResponseEntity".into(), args: vec![TypeArg::Type(TypeRef::named(inner))], dims: 0 }
    }

    fn list_of(inner: TypeRef) -> TypeRef {
        TypeRef { name: "List".into(), args: vec![TypeArg::Type(inner)], dims: 0 }
    }

    #[test]
    fn external_page_uses_spring_shape_not_the_project_page() {
        // 项目里恰好也有一个同名 Page，但 Ctl 显式 import 的是 Spring Data 的 Page。
        // 这种情况必须按「外部泛型容器」处理，不能拿项目内那个 Page 的字段硬凑。
        let sources = vec![
            (
                "/p/com/acme/web/Ctl.java".to_string(),
                r#"
package com.acme.web;
import org.springframework.data.domain.Page;
import com.acme.dto.Item;
public class Ctl {
    public Page<Item> list() { return null; }
}
"#
                .to_string(),
            ),
            (
                "/p/com/acme/dto/Item.java".to_string(),
                "package com.acme.dto;\npublic class Item { private String sku; }\n".to_string(),
            ),
            (
                "/p/com/acme/web/Page.java".to_string(),
                "package com.acme.web;\npublic class Page { private int total; }\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.web.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef { name: "Page".into(), args: vec![TypeArg::Type(TypeRef::named("Item"))], dims: 0 };

        let built = resolver.build(&ty, ctl);
        assert_eq!(built.kind.label(), "object", "外部 Page<T> 应按 Spring Data 的分页对象输出");
        assert!(built.children.iter().any(|field| field.name == "content"));
        assert!(built.children.iter().any(|field| field.name == "totalElements"));
        assert!(!built.children.iter().any(|field| field.name == "total"), "不能退回项目内同名 Page");
        let content = built.children.iter().find(|field| field.name == "content").unwrap();
        assert_eq!(content.kind.label(), "object[]");
        assert_eq!(content.children[0].name, "sku");
    }

    #[test]
    fn serialized_name_renames_fields() {
        let sources = vec![(
            "/p/com/acme/Renamed.java".to_string(),
            r#"
package com.acme;
public class Renamed {
    @SerializedName("user_name")
    private String userName;
}
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let class = index.by_fqn("com.acme.Renamed").unwrap();
        let resolver = Resolver::new(&index, 10);
        let tree = resolver.build(&TypeRef::named("Renamed"), class);
        assert_eq!(tree.children[0].name, "user_name");
    }

    #[test]
    fn record_components_use_class_param_docs() {
        let sources = vec![(
            "/p/com/acme/UserRecord.java".to_string(),
            r#"
package com.acme;
/**
 * 用户
 * @param id 用户 id
 * @param name 用户名
 */
public record UserRecord(long id, String name) {}
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let class = index.by_fqn("com.acme.UserRecord").unwrap();
        let resolver = Resolver::new(&index, 10);
        let tree = resolver.build(&TypeRef::named("UserRecord"), class);
        assert_eq!(tree.children[0].name, "id");
        assert_eq!(tree.children[0].desc, "用户 id");
        assert_eq!(tree.children[1].desc, "用户名");
    }

    #[test]
    fn interfaces_are_not_expanded() {
        let sources = vec![
            (
                "/p/com/acme/Marker.java".to_string(),
                "package com.acme;\npublic interface Marker { int X = 1; }\n".to_string(),
            ),
            (
                "/p/com/acme/Holder.java".to_string(),
                "package com.acme;\npublic class Holder { private Marker marker; }\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let class = index.by_fqn("com.acme.Holder").unwrap();
        let resolver = Resolver::new(&index, 10);
        let tree = resolver.build(&TypeRef::named("Holder"), class);
        let marker = tree.children.iter().find(|f| f.name == "marker").unwrap();
        assert_eq!(marker.kind, Kind::Object);
        assert!(marker.children.is_empty(), "接口字段不展开");
    }

    #[test]
    fn maps_spring_data_page_to_paging_fields() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
import org.springframework.data.domain.Page;
public class Ctl {
    private Page<User> users;
}
class User { private long id; private String name; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef {
            name: "Page".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, ctl);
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
        let content = page.children.iter().find(|field| field.name == "content").unwrap();
        assert_eq!(content.kind.label(), "object[]");
        assert_eq!(content.children[0].name, "id");
    }

    #[test]
    fn maps_spring_data_slice_to_paging_fields() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
import org.springframework.data.domain.Slice;
public class Ctl {
    private Slice<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef {
            name: "Slice".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let slice = resolver.build(&ty, ctl);
        let names: Vec<&str> = slice.children.iter().map(|field| field.name.as_str()).collect();
        assert!(names.contains(&"content"));
        assert!(names.contains(&"hasNext"));
        assert!(!names.contains(&"totalElements"));
    }

    #[test]
    fn maps_mybatis_page_to_paging_fields() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
import com.baomidou.mybatisplus.extension.plugins.pagination.Page;
public class Ctl {
    private Page<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef {
            name: "Page".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, ctl);
        let names: Vec<&str> = page.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["records", "total", "size", "current", "pages"]);
        assert_eq!(page.children[0].kind.label(), "object[]");
    }

    #[test]
    fn ambiguous_page_keeps_array_fallback() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
public class Ctl {
    private Page<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef {
            name: "Page".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, ctl);
        assert_eq!(page.kind.label(), "object[]");
        assert_eq!(page.children[0].name, "id");
    }

    #[test]
    fn window_keeps_array_fallback() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
import org.springframework.data.domain.Window;
public class Ctl {
    private Window<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let resolver = Resolver::new(&index, 10);
        let ty = TypeRef {
            name: "Window".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let window = resolver.build(&ty, ctl);
        assert_eq!(window.kind.label(), "object[]");
        assert_eq!(window.children[0].name, "id");
    }

    fn shapes(raw: &str) -> TypeShapes {
        let (shapes, warnings) = TypeShapes::parse(raw);
        assert!(warnings.is_empty(), "{warnings:?}");
        shapes
    }

    #[test]
    fn user_shape_merges_with_parsed_project_fields() {
        let sources = vec![(
            "/p/com/acme/PageResult.java".to_string(),
            r#"
package com.acme;
public class PageResult<T> {
    private long total;
    private T[] records;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let class = index.by_fqn("com.acme.PageResult").unwrap();
        let shapes = shapes(
            r#"{
              "com.acme.PageResult": {
                "fields": [
                  { "name": "pageNo", "type": "int" },
                  { "name": "pageSize", "type": "int" }
                ]
              }
            }"#,
        );
        let resolver = Resolver::with_shapes(&index, 10, shapes);
        let ty = TypeRef {
            name: "PageResult".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let tree = resolver.build(&ty, class);
        let names: Vec<&str> = tree.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["total", "records", "pageNo", "pageSize"]);

        let records = tree.children.iter().find(|field| field.name == "records").unwrap();
        assert_eq!(records.kind.label(), "object[]");
        assert_eq!(records.children[0].name, "id");
    }

    #[test]
    fn user_shape_merges_with_builtin_page_and_keeps_content() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
import org.springframework.data.domain.Page;
public class Ctl {
    private Page<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let shapes = shapes(
            r#"{
              "org.springframework.data.domain.Page": {
                "fields": [
                  { "name": "totalElements", "type": "int" },
                  { "name": "pageNo", "type": "int" }
                ]
              }
            }"#,
        );
        let resolver = Resolver::with_shapes(&index, 10, shapes);
        let ty = TypeRef {
            name: "Page".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, ctl);
        let content = page.children.iter().find(|field| field.name == "content").unwrap();
        assert_eq!(content.children[0].name, "id");
        let total = page.children.iter().find(|field| field.name == "totalElements").unwrap();
        assert_eq!(total.kind, Kind::Int);
        assert!(page.children.iter().any(|field| field.name == "pageNo"));
    }

    #[test]
    fn user_shape_builds_external_custom_page() {
        let sources = vec![(
            "/p/com/acme/Ctl.java".to_string(),
            r#"
package com.acme;
public class Ctl {
    private com.acme.common.CustomPage<User> users;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        let shapes = shapes(
            r#"{
              "com.acme.common.CustomPage": {
                "fields": [
                  { "name": "records", "type": "T[]" },
                  { "name": "total", "type": "long" }
                ]
              }
            }"#,
        );
        let resolver = Resolver::with_shapes(&index, 10, shapes);
        let ty = TypeRef {
            name: "com.acme.common.CustomPage".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, ctl);
        let names: Vec<&str> = page.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["records", "total"]);
        assert_eq!(page.children[0].children[0].name, "id");
    }

    #[test]
    fn user_shape_supplies_external_parent_fields() {
        let sources = vec![(
            "/p/com/acme/MyPage.java".to_string(),
            r#"
package com.acme;
import com.acme.common.BasePage;
public class MyPage<T> extends BasePage<T> {
    private String extra;
}
class User { private long id; }
"#
            .to_string(),
        )];
        let index = TypeIndex::build_from_sources(&sources);
        let class = index.by_fqn("com.acme.MyPage").unwrap();
        let shapes = shapes(
            r#"{
              "com.acme.common.BasePage": {
                "fields": [
                  { "name": "pageNo", "type": "int" },
                  { "name": "pageSize", "type": "int" }
                ]
              }
            }"#,
        );
        let resolver = Resolver::with_shapes(&index, 10, shapes);
        let ty = TypeRef {
            name: "MyPage".into(),
            args: vec![TypeArg::Type(TypeRef::named("User"))],
            dims: 0,
        };
        let page = resolver.build(&ty, class);
        let names: Vec<&str> = page.children.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["pageNo", "pageSize", "extra"]);
    }
}
