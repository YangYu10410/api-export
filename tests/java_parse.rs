//! 解析器层：fixture → AST。

mod common;

use api_export::java::{parse_unit, ClassKind};

fn unit(path: &str) -> api_export::java::Unit {
    let source = common::sources().into_iter().find(|(file, _)| file.ends_with(path)).expect("fixture").1;
    parse_unit(path, &source)
}

#[test]
fn parses_controller_annotations_and_methods() {
    let unit = unit("UserController.java");
    assert_eq!(unit.package, "com.acme.user");
    assert!(unit.imports.iter().any(|i| i == "com.acme.common.Result"));

    let class = unit.classes.iter().find(|c| c.simple == "UserController").unwrap();
    assert_eq!(class.fqn, "com.acme.user.UserController");
    assert_eq!(class.kind, ClassKind::Class);
    assert_eq!(class.doc.summary(), "用户接口");
    assert!(class.annotation("RestController").is_some());
    assert_eq!(class.annotation("RequestMapping").unwrap().value_or_path(), vec!["/api/users"]);

    let names: Vec<&str> = class.methods.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, vec!["create", "get", "delete", "list", "upload", "helper"]);
}

#[test]
fn parses_method_signatures_and_parameter_annotations() {
    let unit = unit("UserController.java");
    let class = unit.classes.iter().find(|c| c.simple == "UserController").unwrap();

    let create = class.methods.iter().find(|m| m.name == "create").unwrap();
    assert_eq!(create.ret.as_ref().unwrap().name, "Result");
    assert_eq!(create.ret.as_ref().unwrap().args.len(), 1);
    assert!(create.params[0].annotations.iter().any(|a| a.is("RequestBody")));
    assert_eq!(create.doc.summary(), "创建用户");

    let get = class.methods.iter().find(|m| m.name == "get").unwrap();
    let path_var = get.params[0].annotations.iter().find(|a| a.is("PathVariable")).unwrap();
    assert_eq!(path_var.value_or_path(), vec!["id".to_string()]);

    let list = class.methods.iter().find(|m| m.name == "list").unwrap();
    assert_eq!(list.params.len(), 2);
    let page = list.params[0].annotations.iter().find(|a| a.is("RequestParam")).unwrap();
    assert_eq!(page.string("defaultValue").as_deref(), Some("1"));
}

#[test]
fn parses_nested_enum_and_validations() {
    let unit = unit("CreateUserRequest.java");
    let class = unit.classes.iter().find(|c| c.simple == "CreateUserRequest").unwrap();
    assert_eq!(class.fields.len(), 3);
    assert_eq!(class.fields[0].name, "name");
    assert!(class.fields[0].annotations.iter().any(|a| a.is("NotBlank")));
    assert_eq!(class.fields[0].doc.summary(), "用户名");

    let role = unit
        .classes
        .iter()
        .find(|c| c.simple == "Role")
        .expect("嵌套 enum 应被单独解析出来");
    assert_eq!(role.kind, ClassKind::Enum);
    assert_eq!(role.fqn, "com.acme.user.dto.CreateUserRequest.Role");
    assert_eq!(role.enum_values, vec!["ADMIN".to_string(), "MEMBER".to_string()]);
}

#[test]
fn records_method_line_ranges() {
    let source = r#"package com.acme;

@RestController
public class Ctl {
    /**
     * one
     */
    @GetMapping("/one")
    public String one() { return ""; }

    @GetMapping("/two")
    public String two() {
        return "";
    }
}
"#;
    let unit = parse_unit("/p/com/acme/Ctl.java", source);
    let class = unit.classes.iter().find(|c| c.simple == "Ctl").unwrap();
    let one = class.methods.iter().find(|m| m.name == "one").unwrap();
    let two = class.methods.iter().find(|m| m.name == "two").unwrap();
    assert!(one.line_start <= 5 && one.line_end >= 9, "{}..{}", one.line_start, one.line_end);
    assert!(two.line_start <= 11 && two.line_end >= 14, "{}..{}", two.line_start, two.line_end);
}

#[test]
fn parses_generic_result_fields() {
    let unit = unit("Result.java");
    let class = unit.classes.iter().find(|c| c.simple == "Result").unwrap();
    assert_eq!(class.type_params, vec!["T".to_string()]);
    let data = class.fields.iter().find(|f| f.name == "data").unwrap();
    assert_eq!(data.ty.name, "T");
}
