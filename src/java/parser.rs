//! Java 源码 → AST（只覆盖导出接口需要的子集）。
//!
//! 单趟递归下降，遇到不认识的构造就跳过，不追求语法完整；目标是把
//! 类/嵌套类/record/enum、字段、方法签名、注解与 Javadoc 稳定地取出来。
//!
//! 不解析方法体（只有 `skip_balanced` 跳过），也不做类型检查。

use crate::java::scanner::{parse_javadoc, Scanner};
use crate::model::{Annotation, ArgValue, Javadoc, TypeArg, TypeRef};

/// 类声明的种类。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClassKind {
    #[default]
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
}

/// 字段声明。
#[derive(Clone, Debug, Default)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeRef,
    pub annotations: Vec<Annotation>,
    pub doc: Javadoc,
    pub is_static: bool,
    pub is_final: bool,
    pub is_transient: bool,
    /// 字段初始化表达式原文（只用于解析字符串常量）。
    pub init: Option<String>,
}

/// 方法形参。
#[derive(Clone, Debug, Default)]
pub struct ParamDecl {
    pub name: String,
    pub ty: TypeRef,
    pub annotations: Vec<Annotation>,
}

/// 方法声明（构造器的 `ret` 为 `None`）。
#[derive(Clone, Debug, Default)]
pub struct MethodDecl {
    pub name: String,
    pub ret: Option<TypeRef>,
    pub params: Vec<ParamDecl>,
    pub annotations: Vec<Annotation>,
    pub doc: Javadoc,
    pub is_static: bool,
    /// 1-based source line range, including Javadoc/annotations and the body.
    pub line_start: usize,
    pub line_end: usize,
}

/// 类声明。
#[derive(Clone, Debug, Default)]
pub struct ClassInfo {
    pub fqn: String,
    pub simple: String,
    pub package: String,
    pub file: String,
    pub kind: ClassKind,
    pub doc: Javadoc,
    pub annotations: Vec<Annotation>,
    pub type_params: Vec<String>,
    pub extends: Vec<TypeRef>,
    pub implements: Vec<TypeRef>,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<MethodDecl>,
    pub enum_values: Vec<String>,
    /// 文件级 import 的副本，索引解析类型时用。
    pub imports: Vec<String>,
}

impl ClassInfo {
    pub fn annotation(&self, simple: &str) -> Option<&Annotation> {
        self.annotations.iter().find(|a| a.is(simple))
    }
}

/// 一个编译单元。
#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub package: String,
    pub imports: Vec<String>,
    pub classes: Vec<ClassInfo>,
}

/// 解析一个 `.java` 文件。`file` 只用于回填到 `ClassInfo::file`。
pub fn parse_unit(file: &str, src: &str) -> Unit {
    let mut sc = Scanner::new(src);
    let mut unit = Unit::default();

    if sc.keyword("package") {
        if let Some(name) = sc.qualified_name() {
            unit.package = name;
        }
        let _ = sc.eat(";");
    }

    loop {
        let save = sc.pos();
        if !sc.keyword("import") {
            sc.set_pos(save);
            break;
        }
        let _ = sc.keyword("static");
        let mut name = sc.qualified_name().unwrap_or_default();
        if sc.at(".*") {
            name.push_str(".*");
            sc.set_pos(sc.pos() + 2);
        }
        if !name.is_empty() {
            unit.imports.push(name);
        }
        let _ = sc.eat(";");
    }

    let package = unit.package.clone();
    let imports = unit.imports.clone();
    let mut classes = Vec::new();

    loop {
        // 只看不吃：用克隆确认后面还有内容，但把 Javadoc 留给 collect_pre。
        // 否则这里的 `sc.skip()` 会把类/方法/字段的文档注释直接吞掉，
        // 后面 collect_pre 永远读不到文档注释。
        let mut probe = sc.clone();
        probe.skip();
        if probe.at_end() {
            break;
        }
        let before = sc.pos();
        let pre = collect_pre(&mut sc);
        sc.skip();
        if sc.at_end() {
            break;
        }
        parse_type_decl_after_pre(&mut sc, &package, &imports, file, pre, &[], &mut classes);
        if sc.pos() == before {
            sc.bump();
        }
    }

    unit.classes = classes;
    unit
}

#[derive(Default)]
struct Mods {
    is_static: bool,
    is_final: bool,
    is_transient: bool,
}

#[derive(Default)]
struct Pre {
    doc: Javadoc,
    annotations: Vec<Annotation>,
    mods: Mods,
}

/// 收集 Javadoc + 注解 + 修饰符。
fn collect_pre(sc: &mut Scanner) -> Pre {
    let mut pre = Pre::default();

    loop {
        if let Some(raw) = sc.skip_trivia_doc() {
            pre.doc = parse_javadoc(&raw);
        }
        sc.skip();
        if sc.at("@") && !sc.at("@interface") {
            let save = sc.pos();
            match parse_annotation(sc) {
                Some(annotation) => {
                    pre.annotations.push(annotation);
                    continue;
                }
                None => {
                    sc.set_pos(save);
                    break;
                }
            }
        }
        break;
    }

    loop {
        let save = sc.pos();
        let Some(word) = sc.ident() else { break };
        match word.as_str() {
            "public" | "private" | "protected" | "abstract" | "strictfp" | "sealed" | "native"
            | "synchronized" | "volatile" | "default" => {}
            "static" => pre.mods.is_static = true,
            "final" => pre.mods.is_final = true,
            "transient" => pre.mods.is_transient = true,
            _ => {
                sc.set_pos(save);
                break;
            }
        }
    }

    pre
}

/// 在 `collect_pre` 之后解析一个类型声明；不是类型声明则返回 false 且不保证位置不变。
fn parse_type_decl_after_pre(
    sc: &mut Scanner,
    package: &str,
    imports: &[String],
    file: &str,
    pre: Pre,
    outer: &[String],
    out: &mut Vec<ClassInfo>,
) -> bool {
    let kind = if sc.keyword("class") {
        Some(ClassKind::Class)
    } else if sc.keyword("interface") {
        Some(ClassKind::Interface)
    } else if sc.keyword("enum") {
        Some(ClassKind::Enum)
    } else if sc.keyword("record") {
        Some(ClassKind::Record)
    } else if sc.eat("@interface") {
        Some(ClassKind::Annotation)
    } else {
        None
    };
    let Some(kind) = kind else { return false };
    let Some(simple) = sc.ident() else { return false };

    sc.skip();
    let type_params = if sc.at("<") { parse_type_params(sc) } else { Vec::new() };

    let mut fields = Vec::new();
    if kind == ClassKind::Record {
        parse_record_components(sc, &mut fields);
    }

    let mut extends = Vec::new();
    let mut implements = Vec::new();
    loop {
        if sc.keyword("extends") {
            loop {
                sc.skip();
                if sc.at("{") || sc.at_end() {
                    break;
                }
                match parse_type(sc) {
                    Some(ty) => extends.push(ty),
                    None => break,
                }
                sc.skip();
                if !sc.eat(",") {
                    break;
                }
            }
            continue;
        }
        if sc.keyword("implements") {
            loop {
                sc.skip();
                if sc.at("{") || sc.at_end() {
                    break;
                }
                match parse_type(sc) {
                    Some(ty) => implements.push(ty),
                    None => break,
                }
                sc.skip();
                if !sc.eat(",") {
                    break;
                }
            }
            continue;
        }
        break;
    }

    let mut chain: Vec<String> = outer.to_vec();
    chain.push(simple.clone());
    let fqn = if package.is_empty() { chain.join(".") } else { format!("{}.{}", package, chain.join(".")) };

    let mut class = ClassInfo {
        fqn,
        simple,
        package: package.to_string(),
        file: file.to_string(),
        kind,
        doc: pre.doc,
        annotations: pre.annotations,
        type_params,
        extends,
        implements,
        fields,
        methods: Vec::new(),
        enum_values: Vec::new(),
        imports: imports.to_vec(),
    };

    sc.skip();
    if sc.eat("{") {
        parse_members(sc, &mut class, package, imports, file, &chain, out);
    }
    out.push(class);
    true
}

fn parse_members(
    sc: &mut Scanner,
    class: &mut ClassInfo,
    package: &str,
    imports: &[String],
    file: &str,
    chain: &[String],
    out: &mut Vec<ClassInfo>,
) {
    if class.kind == ClassKind::Enum {
        parse_enum_constants(sc, class);
    }

    loop {
        // 同 parse_unit：只看不吃，Javadoc 留给 collect_pre。
        if sc.at_end() {
            return;
        }
        let mut probe = sc.clone();
        probe.skip();
        if probe.at_end() {
            return;
        }
        if probe.at("}") {
            sc.set_pos(probe.pos() + 1);
            return;
        }
        if probe.at(";") {
            sc.set_pos(probe.pos() + 1);
            continue;
        }

        // 实例/静态初始化块
        if probe.at("{") {
            sc.set_pos(probe.pos());
            sc.skip_balanced('{', '}');
            continue;
        }
        let mut after_static = probe.clone();
        if after_static.keyword("static") {
            after_static.skip();
            if after_static.at("{") {
                sc.set_pos(after_static.pos());
                sc.skip_balanced('{', '}');
                continue;
            }
        }

        let before = sc.pos();
        let pre = collect_pre(sc);
        sc.skip();
        if sc.at_end() {
            return;
        }
        if sc.at("}") {
            sc.bump();
            return;
        }
        if sc.at("{") {
            sc.skip_balanced('{', '}');
            continue;
        }

        // 嵌套类型
        if peek_type_kind(sc).is_some() {
            parse_type_decl_after_pre(sc, package, imports, file, pre, chain, out);
            continue;
        }

        // 泛型方法 `<T> T foo()`
        sc.skip();
        if sc.at("<") {
            sc.skip_generic();
        }

        // 构造器：`Name(`
        let ctor_save = sc.pos();
        if let Some(name) = sc.ident() {
            sc.skip();
            if sc.at("(") && name == class.simple {
                let params = parse_params(sc);
                skip_throws(sc);
                sc.skip();
                if sc.at("{") {
                    sc.skip_balanced('{', '}');
                } else {
                    let _ = sc.eat(";");
                }
                class.methods.push(MethodDecl {
                    name,
                    ret: None,
                    params,
                    annotations: pre.annotations,
                    doc: pre.doc,
                    is_static: pre.mods.is_static,
                    line_start: sc.line_at(before),
                    line_end: sc.line_at(sc.pos()),
                });
                continue;
            }
        }
        sc.set_pos(ctor_save);

        // 字段或方法
        let Some(ty) = parse_type(sc) else {
            if sc.pos() == before {
                sc.bump();
            }
            continue;
        };
        let Some(name) = sc.ident() else {
            continue;
        };
        sc.skip();
        if sc.at("(") {
            let params = parse_params(sc);
            skip_throws(sc);
            sc.skip();
            if sc.at("{") {
                sc.skip_balanced('{', '}');
            } else {
                let _ = sc.eat(";");
            }
            class.methods.push(MethodDecl {
                name,
                ret: Some(ty),
                params,
                annotations: pre.annotations,
                doc: pre.doc,
                is_static: pre.mods.is_static,
                line_start: sc.line_at(before),
                line_end: sc.line_at(sc.pos()),
            });
            continue;
        }

        // 字段声明符（可能一行多个：`int a, b = 1;`）
        let mut field_name = name;
        let mut is_first = true;
        loop {
            let mut field_ty = ty.clone();
            // C 风格数组：`int a[]`
            loop {
                sc.skip();
                if sc.at("[") {
                    let save = sc.pos();
                    sc.set_pos(save + 1);
                    sc.skip();
                    if sc.at("]") {
                        sc.set_pos(sc.pos() + 1);
                        field_ty.dims = field_ty.dims.saturating_add(1);
                    } else {
                        sc.set_pos(save);
                        break;
                    }
                } else {
                    break;
                }
            }

            sc.skip();
            let init = if sc.at("=") {
                sc.set_pos(sc.pos() + 1);
                let start = sc.pos();
                sc.skip_expression(&[',', ';']);
                Some(sc.slice(start, sc.pos()).trim().to_string())
            } else {
                None
            };

            class.fields.push(FieldDecl {
                name: field_name.clone(),
                ty: field_ty,
                annotations: if is_first { pre.annotations.clone() } else { Vec::new() },
                doc: if is_first { pre.doc.clone() } else { Javadoc::default() },
                is_static: pre.mods.is_static,
                is_final: pre.mods.is_final,
                is_transient: pre.mods.is_transient,
                init,
            });
            is_first = false;

            sc.skip();
            if sc.eat(",") {
                match sc.ident() {
                    Some(next) => {
                        field_name = next;
                        continue;
                    }
                    None => break,
                }
            }
            let _ = sc.eat(";");
            break;
        }
    }
}

/// enum 常量段：`A, B("x"), C { ... };`
fn parse_enum_constants(sc: &mut Scanner, class: &mut ClassInfo) {
    loop {
        sc.skip();
        if sc.at_end() || sc.at("}") || sc.eat(";") {
            return;
        }
        while sc.at("@") {
            if parse_annotation(sc).is_none() {
                break;
            }
            sc.skip();
        }
        let Some(name) = sc.ident() else { return };
        class.enum_values.push(name);

        sc.skip();
        if sc.at("(") {
            sc.skip_balanced('(', ')');
        }
        sc.skip();
        if sc.at("{") {
            sc.skip_balanced('{', '}');
        }
        sc.skip();
        if sc.eat(",") {
            continue;
        }
        if sc.eat(";") {
            return;
        }
        if sc.at("}") {
            return;
        }
        sc.bump();
    }
}

/// record 的头部组件当作字段：`record User(long id, String name)`。
fn parse_record_components(sc: &mut Scanner, fields: &mut Vec<FieldDecl>) {
    sc.skip();
    if !sc.eat("(") {
        return;
    }
    loop {
        sc.skip();
        if sc.at(")") {
            sc.bump();
            return;
        }
        let mut annotations = Vec::new();
        while sc.at("@") {
            match parse_annotation(sc) {
                Some(a) => annotations.push(a),
                None => break,
            }
            sc.skip();
        }
        let Some(ty) = parse_type(sc) else {
            sc.bump();
            continue;
        };
        let Some(name) = sc.ident() else {
            sc.bump();
            continue;
        };
        fields.push(FieldDecl {
            name,
            ty,
            annotations,
            doc: Javadoc::default(),
            is_static: false,
            is_final: false,
            is_transient: false,
            init: None,
        });
        sc.skip();
        if sc.eat(",") {
            continue;
        }
        if sc.at(")") {
            sc.bump();
            return;
        }
        sc.bump();
    }
}

fn parse_params(sc: &mut Scanner) -> Vec<ParamDecl> {
    let mut params = Vec::new();
    sc.skip();
    if !sc.eat("(") {
        return params;
    }
    loop {
        sc.skip();
        if sc.at(")") {
            sc.bump();
            return params;
        }
        let mut annotations = Vec::new();
        while sc.at("@") {
            match parse_annotation(sc) {
                Some(a) => annotations.push(a),
                None => break,
            }
            sc.skip();
        }
        let _ = sc.keyword("final");
        let Some(ty) = parse_type(sc) else { return params };
        let Some(name) = sc.ident() else { return params };
        params.push(ParamDecl { name, ty, annotations });
        sc.skip();
        if sc.eat(",") {
            continue;
        }
        if sc.at(")") {
            sc.bump();
        }
        return params;
    }
}

fn skip_throws(sc: &mut Scanner) {
    if !sc.keyword("throws") {
        return;
    }
    loop {
        sc.skip();
        if sc.at("{") || sc.at(";") || sc.at_end() {
            return;
        }
        if parse_type(sc).is_none() {
            return;
        }
        sc.skip();
        if !sc.eat(",") {
            return;
        }
    }
}

/// 解析一个类型引用。调用前不需要手动 skip。
pub fn parse_type(sc: &mut Scanner) -> Option<TypeRef> {
    sc.skip();
    // 类型注解：`@NonNull String`
    while sc.at("@") && !sc.at("@interface") {
        let save = sc.pos();
        if parse_annotation(sc).is_none() {
            sc.set_pos(save);
            break;
        }
        sc.skip();
    }

    let name = sc.qualified_name()?;
    sc.skip();
    let args = if sc.at("<") { parse_type_args(sc) } else { Vec::new() };

    let mut dims = 0u8;
    loop {
        sc.skip();
        if sc.at("[") {
            let save = sc.pos();
            sc.set_pos(save + 1);
            sc.skip();
            if sc.at("]") {
                sc.set_pos(sc.pos() + 1);
                dims = dims.saturating_add(1);
            } else {
                sc.set_pos(save);
                break;
            }
        } else {
            break;
        }
    }
    sc.skip();
    if sc.at("...") {
        sc.set_pos(sc.pos() + 3);
        dims = dims.saturating_add(1);
    }

    Some(TypeRef { name, args, dims })
}

fn parse_type_args(sc: &mut Scanner) -> Vec<TypeArg> {
    let mut out = Vec::new();
    sc.skip();
    if !sc.eat("<") {
        return out;
    }
    loop {
        sc.skip();
        if sc.at_end() {
            return out;
        }
        if sc.eat(">") {
            return out;
        }
        if sc.at("?") {
            sc.set_pos(sc.pos() + 1);
            sc.skip();
            let mut bound = None;
            if sc.keyword("extends") || sc.keyword("super") {
                bound = parse_type(sc);
            }
            out.push(TypeArg::Wildcard(bound));
        } else if let Some(ty) = parse_type(sc) {
            out.push(TypeArg::Type(ty));
        } else {
            sc.skip_expression(&[',', '>']);
        }
        sc.skip();
        if sc.eat(",") {
            continue;
        }
        let _ = sc.eat(">");
        return out;
    }
}

fn parse_type_params(sc: &mut Scanner) -> Vec<String> {
    let mut out = Vec::new();
    sc.skip();
    if !sc.eat("<") {
        return out;
    }
    loop {
        sc.skip();
        if sc.at_end() || sc.eat(">") {
            return out;
        }
        while sc.at("@") {
            if parse_annotation(sc).is_none() {
                break;
            }
            sc.skip();
        }
        let Some(name) = sc.ident() else {
            sc.bump();
            continue;
        };
        out.push(name);
        sc.skip();
        if sc.keyword("extends") {
            let _ = parse_type(sc);
            loop {
                sc.skip();
                if !sc.eat("&") {
                    break;
                }
                let _ = parse_type(sc);
            }
        }
        sc.skip();
        if sc.eat(",") {
            continue;
        }
        let _ = sc.eat(">");
        return out;
    }
}

/// 解析一个注解。失败时返回 `None`（调用方负责回退位置）。
pub fn parse_annotation(sc: &mut Scanner) -> Option<Annotation> {
    sc.skip();
    if !sc.eat("@") {
        return None;
    }
    let name = sc.qualified_name()?;
    let mut args: Vec<(Option<String>, ArgValue)> = Vec::new();

    sc.skip();
    if sc.at("(") {
        sc.set_pos(sc.pos() + 1);
        loop {
            sc.skip();
            if sc.at_end() {
                break;
            }
            if sc.eat(")") {
                break;
            }
            let save = sc.pos();
            let mut key = None;
            if let Some(id) = sc.ident() {
                sc.skip();
                if sc.at("=") && !sc.at("==") {
                    sc.set_pos(sc.pos() + 1);
                    key = Some(id);
                } else {
                    sc.set_pos(save);
                }
            }
            let value = parse_annotation_value(sc);
            args.push((key, value));
            sc.skip();
            if sc.eat(",") {
                continue;
            }
            let _ = sc.eat(")");
            break;
        }
    }

    Some(Annotation { name, args })
}

fn parse_annotation_value(sc: &mut Scanner) -> ArgValue {
    sc.skip();
    if sc.at("{") {
        sc.set_pos(sc.pos() + 1);
        let mut items = Vec::new();
        loop {
            sc.skip();
            if sc.at_end() {
                break;
            }
            if sc.eat("}") {
                break;
            }
            items.push(parse_annotation_value(sc));
            sc.skip();
            if sc.eat(",") {
                continue;
            }
            let _ = sc.eat("}");
            break;
        }
        return ArgValue::Array(items);
    }
    if sc.at("\"") {
        return ArgValue::Str(sc.string_literal().unwrap_or_default());
    }
    if sc.keyword("true") {
        return ArgValue::Bool(true);
    }
    if sc.keyword("false") {
        return ArgValue::Bool(false);
    }
    if let Some(number) = sc.number() {
        return ArgValue::Int(number);
    }

    let start = sc.pos();
    sc.skip_expression(&[',', ')', '}']);
    let text = sc.slice(start, sc.pos()).trim().to_string();
    classify_raw(&text)
}

fn classify_raw(text: &str) -> ArgValue {
    if text.is_empty() {
        return ArgValue::Raw(String::new());
    }
    if text.ends_with(".class") {
        return ArgValue::Raw(text.to_string());
    }
    if let Some(last) = text.rsplit('.').next() {
        if !last.is_empty() && last.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit()) {
            return ArgValue::Enum(text.to_string());
        }
    }
    ArgValue::Raw(text.to_string())
}

fn peek_type_kind(sc: &mut Scanner) -> Option<ClassKind> {
    let save = sc.pos();
    let kind = if sc.keyword("class") {
        Some(ClassKind::Class)
    } else if sc.keyword("interface") {
        Some(ClassKind::Interface)
    } else if sc.keyword("enum") {
        Some(ClassKind::Enum)
    } else if sc.keyword("record") {
        Some(ClassKind::Record)
    } else if sc.eat("@interface") {
        Some(ClassKind::Annotation)
    } else {
        None
    };
    sc.set_pos(save);
    kind
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"
package com.acme.user;

import java.util.List;
import org.springframework.web.bind.annotation.*;

/**
 * 用户接口
 */
@RestController
@RequestMapping(path = {"/api/users", "/users"})
public class UserController extends BaseController implements Serializable {

    private static final long serialVersionUID = 1L;

    /**
     * 创建用户
     * @param body 请求体
     */
    @PostMapping("/create")
    public Result<User> create(@RequestBody User body) { return null; }

    @GetMapping("/{id}")
    public Result<User> get(@PathVariable("id") Long id) { return null; }

    // 普通注释不影响
    public List<User> list(int page, int size) { return null; }

    static class Result<T> {
        int code;
        T data;
    }
}
"#;

    #[test]
    fn parses_class_annotations_and_paths() {
        let unit = parse_unit("/p/UserController.java", SRC);
        assert_eq!(unit.package, "com.acme.user");
        assert!(unit.imports.iter().any(|i| i.ends_with("annotation.*")));
        let class = unit.classes.iter().find(|c| c.simple == "UserController").unwrap();
        assert_eq!(class.fqn, "com.acme.user.UserController");
        assert_eq!(class.doc.summary(), "用户接口");
        assert!(class.annotation("RestController").is_some());
        let mapping = class.annotation("RequestMapping").unwrap();
        assert_eq!(mapping.value_or_path(), vec!["/api/users".to_string(), "/users".to_string()]);
        assert_eq!(class.extends.len(), 1);
        assert_eq!(class.extends[0].name, "BaseController");
    }

    #[test]
    fn parses_methods_params_and_returns() {
        let unit = parse_unit("/p/UserController.java", SRC);
        let class = unit.classes.iter().find(|c| c.simple == "UserController").unwrap();
        assert_eq!(class.methods.len(), 3);

        let create = class.methods.iter().find(|m| m.name == "create").unwrap();
        assert_eq!(create.doc.summary(), "创建用户");
        assert_eq!(create.ret.as_ref().unwrap().name, "Result");
        assert_eq!(create.params.len(), 1);
        assert!(create.params[0].annotations.iter().any(|a| a.is("RequestBody")));

        let get = class.methods.iter().find(|m| m.name == "get").unwrap();
        let path_var = get.params[0].annotations.iter().find(|a| a.is("PathVariable")).unwrap();
        assert_eq!(path_var.value_or_path(), vec!["id".to_string()]);
    }

    #[test]
    fn parses_nested_classes_with_fqn() {
        let unit = parse_unit("/p/UserController.java", SRC);
        assert!(unit.classes.iter().any(|c| c.fqn == "com.acme.user.UserController.Result"));
    }

    #[test]
    fn parses_records_and_enums() {
        let src = r#"
package com.acme;
public record User(long id, String name) {}
enum Status { ACTIVE, INACTIVE("x") }
"#;
        let unit = parse_unit("/p/User.java", src);
        let user = unit.classes.iter().find(|c| c.simple == "User").unwrap();
        assert_eq!(user.kind, ClassKind::Record);
        assert_eq!(user.fields.len(), 2);
        assert_eq!(user.fields[1].name, "name");

        let status = unit.classes.iter().find(|c| c.simple == "Status").unwrap();
        assert_eq!(status.kind, ClassKind::Enum);
        assert_eq!(status.enum_values, vec!["ACTIVE".to_string(), "INACTIVE".to_string()]);
    }

    #[test]
    fn parses_generics_wildcards_and_arrays() {
        let src = r#"
package com.acme;
public class Foo {
    private List<List<String>> nested;
    private Map<String, List<User>> map;
    private String[] array;
    private int matrix[][];
    public <T> List<T> pick(@RequestParam(required = false) T[] items) { return null; }
}
"#;
        let unit = parse_unit("/p/Foo.java", src);
        let foo = unit.classes.iter().find(|c| c.simple == "Foo").unwrap();
        assert_eq!(foo.fields.len(), 4);
        assert_eq!(foo.fields[0].ty.name, "List");
        assert_eq!(foo.fields[0].ty.args.len(), 1);
        assert_eq!(foo.fields[2].ty.dims, 1, "String[] 的维度在类型上");
        assert_eq!(foo.fields[3].ty.dims, 2, "int matrix[][] 的维度在变量名后");
        assert!(foo.methods.iter().any(|m| m.name == "pick"));
    }

    #[test]
    fn tolerates_initializer_blocks_and_anonymous_classes() {
        let src = r#"
package com.acme;
public class Bar {
    static { System.out.println("x"); }
    { int a = 1; }
    private final Runnable r = new Runnable() { public void run() {} };
    private int value = 1, other = 2;
}
"#;
        let unit = parse_unit("/p/Bar.java", src);
        let bar = unit.classes.iter().find(|c| c.simple == "Bar").unwrap();
        let names: Vec<&str> = bar.fields.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"r"));
        assert!(names.contains(&"value"));
        assert!(names.contains(&"other"));
    }
}
