//! 解析 `static final String` 常量。
//!
//! 只服务于路径注解：支持字符串字面量、`+` 拼接、同文件/跨文件/接口常量，
//! 以及 `Class.FIELD` / `pkg.Class.FIELD`。解析失败由调用方转成 warning 并跳过接口。

use crate::java::index::Hit;
use crate::java::parser::{ClassInfo, ClassKind};
use crate::java::scanner::Scanner;
use crate::java::TypeIndex;
use crate::model::TypeRef;

/// 解析一个路径常量表达式。
pub fn resolve(expr: &str, from: &ClassInfo, index: &TypeIndex) -> Result<String, String> {
    let mut stack = Vec::new();
    eval(expr, from, index, &mut stack)
}

fn eval(
    expr: &str,
    from: &ClassInfo,
    index: &TypeIndex,
    stack: &mut Vec<(String, String)>,
) -> Result<String, String> {
    let expr = expr.trim();
    if expr.is_empty() {
        return Err("路径表达式为空".to_string());
    }
    if expr.starts_with("\"\"\"") {
        return string_literal(expr);
    }
    let parts = split_concat(expr)?;
    if parts.len() > 1 {
        let mut out = String::new();
        for part in parts {
            out.push_str(&eval(part, from, index, stack)?);
        }
        return Ok(out);
    }
    if expr.starts_with('"') {
        return string_literal(expr);
    }
    resolve_ref(expr, from, index, stack)
}

fn string_literal(expr: &str) -> Result<String, String> {
    let mut sc = Scanner::new(expr);
    let Some(value) = sc.string_literal() else {
        return Err(format!("无法解析字符串表达式：{expr}"));
    };
    sc.skip();
    if !sc.at_end() {
        return Err(format!("不支持的字符串表达式：{expr}"));
    }
    Ok(value)
}

/// 在括号/字符串之外按顶层 `+` 切分。
fn split_concat(expr: &str) -> Result<Vec<&str>, String> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;

    for (offset, ch) in expr.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if in_char {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '\'' {
                in_char = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '\'' => in_char = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return Err(format!("括号不匹配：{expr}"));
                }
            }
            '+' if depth == 0 => {
                parts.push(expr[start..offset].trim());
                start = offset + ch.len_utf8();
            }
            _ => {}
        }
    }
    if in_string || in_char || depth != 0 {
        return Err(format!("表达式不完整：{expr}"));
    }
    parts.push(expr[start..].trim());
    Ok(parts)
}

fn resolve_ref(
    expr: &str,
    from: &ClassInfo,
    index: &TypeIndex,
    stack: &mut Vec<(String, String)>,
) -> Result<String, String> {
    if let Some((owner, field)) = expr.rsplit_once('.') {
        if let Some(class) = resolve_owner(owner.trim(), from, index) {
            return eval_field(class, field.trim(), index, stack);
        }
    }
    if let Some(class) = find_constant_owner(expr, from, index) {
        return eval_field(class, expr, index, stack);
    }
    Err(format!("无法解析常量 `{expr}`（在 {} 中）", from.fqn))
}

fn resolve_owner<'a>(owner: &str, from: &ClassInfo, index: &'a TypeIndex) -> Option<&'a ClassInfo> {
    match index.resolve(&TypeRef::named(owner), Some(from)) {
        Hit::Exact(class) => Some(class),
        _ => None,
    }
}

fn find_constant_owner<'a>(name: &str, from: &'a ClassInfo, index: &'a TypeIndex) -> Option<&'a ClassInfo> {
    // 自身、父类、接口都可以提供常量。
    for class in index.class_chain(from) {
        if class.fields.iter().any(|field| field.name == name) {
            return Some(class);
        }
    }

    // 嵌套类引用外层类的常量：com.acme.Outer.Inner -> com.acme.Outer
    let mut fqn = from.fqn.as_str();
    while let Some((outer, _)) = fqn.rsplit_once('.') {
        if let Some(class) = index.by_fqn(outer) {
            if class.fields.iter().any(|field| field.name == name) {
                return Some(class);
            }
        }
        fqn = outer;
    }

    // 静态 import：字段引用被解析成 com.acme.ApiPaths.USERS 或 com.acme.ApiPaths.*
    for import in &from.imports {
        if let Some(owner) = import.strip_suffix(&format!(".{name}")) {
            if let Some(class) = resolve_owner(owner, from, index) {
                if class.fields.iter().any(|field| field.name == name) {
                    return Some(class);
                }
            }
        }
        if let Some(owner) = import.strip_suffix(".*") {
            if let Some(class) = resolve_owner(owner, from, index) {
                if class.fields.iter().any(|field| field.name == name) {
                    return Some(class);
                }
            }
        }
    }
    None
}

fn eval_field(
    class: &ClassInfo,
    name: &str,
    index: &TypeIndex,
    stack: &mut Vec<(String, String)>,
) -> Result<String, String> {
    let Some(field) = class.fields.iter().find(|field| field.name == name) else {
        return Err(format!("常量 `{}.{}` 不存在", class.fqn, name));
    };
    let is_constant = field.ty.simple_name() == "String"
        && (class.kind == ClassKind::Interface || (field.is_static && field.is_final));
    if !is_constant {
        return Err(format!("`{}.{}` 不是 static final String 常量", class.fqn, name));
    }
    let Some(init) = &field.init else {
        return Err(format!("常量 `{}.{}` 没有初始化表达式", class.fqn, name));
    };

    let key = (class.fqn.clone(), name.to_string());
    if stack.iter().any(|seen| seen == &key) {
        return Err(format!("常量 `{}.{}` 存在循环引用", class.fqn, name));
    }
    stack.push(key);
    let value = eval(init, class, index, stack);
    stack.pop();
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::TypeIndex;

    fn index() -> TypeIndex {
        TypeIndex::build_from_sources(&[
            (
                "/p/com/acme/ApiPaths.java".to_string(),
                r#"package com.acme;
public interface ApiPaths { String USERS = "/users"; }
"#.to_string(),
            ),
            (
                "/p/com/acme/Ctl.java".to_string(),
                r#"
package com.acme;
public class Ctl {
    private static final String BASE = "/api";
    private static final String USERS = BASE + "/users";
}
"#
                .to_string(),
            ),
        ])
    }

    #[test]
    fn resolves_same_file_concat_and_interface_constants() {
        let index = index();
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        assert_eq!(resolve("BASE", ctl, &index).unwrap(), "/api");
        assert_eq!(resolve("USERS", ctl, &index).unwrap(), "/api/users");
        assert_eq!(resolve("\"/v1\"", ctl, &index).unwrap(), "/v1");
        assert_eq!(resolve("ApiPaths.USERS", ctl, &index).unwrap(), "/users");
        assert_eq!(resolve("BASE + ApiPaths.USERS", ctl, &index).unwrap(), "/api/users");
    }

    #[test]
    fn reports_missing_and_ambiguous_constants() {
        let index = index();
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        assert!(resolve("MISSING", ctl, &index).is_err());
        assert!(resolve("com.acme.ApiPaths.MISSING", ctl, &index).is_err());
    }
}
