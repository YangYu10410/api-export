//! Spring 映射层：fixture → ApiDoc。

mod common;

use api_export::java::TypeIndex;
use api_export::model::{ApiDoc, HttpMethod, Kind};
use api_export::spring::{Spring, SpringOptions};

fn collect() -> (TypeIndex, Vec<ApiDoc>) {
    let index = TypeIndex::build_from_sources(&common::sources());
    let options = SpringOptions::default();
    let spring = Spring::new(&index, &options);
    let class = index.by_fqn("com.acme.user.UserController").expect("controller");
    let docs = spring.collect(class);
    (index, docs)
}

#[test]
fn exports_only_mapped_methods() {
    let (_index, docs) = collect();
    let paths: Vec<&str> = docs.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, vec!["/api/users", "/api/users/{id}", "/api/users/{id}", "/api/users", "/api/users/avatar"]);
    assert!(!docs.iter().any(|d| d.name == "helper"), "没有映射注解的方法不导出");
    assert_eq!(docs[0].controller, "UserController");
    assert_eq!(docs[0].controller_desc, "用户接口");
}

#[test]
fn infers_methods_from_annotation_names() {
    let (_index, docs) = collect();
    assert_eq!(docs[0].method, HttpMethod::Post);
    assert_eq!(docs[1].method, HttpMethod::Get);
    assert_eq!(docs[2].method, HttpMethod::Delete);
    assert_eq!(docs[3].method, HttpMethod::Get);
    assert_eq!(docs[4].method, HttpMethod::Post);
}

#[test]
fn builds_request_body_from_dto() {
    let (_index, docs) = collect();
    let create = docs.iter().find(|d| d.name == "创建用户").unwrap();
    let body = create.body.as_ref().expect("有请求体");
    assert_eq!(body.kind, Kind::Object);
    assert_eq!(body.children.len(), 3);

    let name = &body.children[0];
    assert_eq!(name.name, "name");
    assert_eq!(name.kind, Kind::String);
    assert!(name.required, "@NotBlank 应置为必填");
    assert_eq!(name.desc, "用户名");

    let role = &body.children[2];
    assert_eq!(role.name, "role");
    assert_eq!(role.enum_values, vec!["ADMIN".to_string(), "MEMBER".to_string()]);
    assert_eq!(role.desc, "角色");
}

#[test]
fn builds_response_tree_with_generics() {
    let (_index, docs) = collect();
    let create = docs.iter().find(|d| d.name == "创建用户").unwrap();
    let response = create.response.as_ref().expect("有响应");
    assert_eq!(response.children.len(), 3);
    assert_eq!(response.children[0].name, "code");
    assert_eq!(response.children[0].kind, Kind::Int);

    let data = &response.children[2];
    assert_eq!(data.name, "data");
    assert_eq!(data.kind, Kind::Object);
    let ids: Vec<&str> = data.children.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(ids, vec!["id", "name", "createdAt"], "T 应替换成 UserDTO");

    let list = docs.iter().find(|d| d.name == "用户列表").unwrap();
    let data = &list.response.as_ref().unwrap().children[2];
    assert_eq!(data.kind.label(), "object[]");
    assert_eq!(data.children[0].name, "id");
}

#[test]
fn classifies_path_query_and_form_parameters() {
    let (_index, docs) = collect();

    let get = docs.iter().find(|d| d.name == "查询用户").unwrap();
    assert_eq!(get.path_params.len(), 1);
    assert_eq!(get.path_params[0].name, "id");
    assert!(get.path_params[0].required);
    assert!(get.query.is_empty());

    let list = docs.iter().find(|d| d.name == "用户列表").unwrap();
    assert_eq!(list.query.len(), 2);
    assert_eq!(list.query[0].name, "page");
    assert_eq!(list.query[0].value, "1", "defaultValue 应保留");
    assert_eq!(list.query[1].name, "size");
    assert_eq!(list.query[1].value, "20");

    let upload = docs.iter().find(|d| d.name == "上传头像").unwrap();
    assert!(upload.is_multipart());
    assert_eq!(upload.form.len(), 1);
    assert_eq!(upload.form[0].name, "file");
    assert!(upload.form[0].is_file);
    assert_eq!(upload.content_type(), Some("multipart/form-data"));
}

#[test]
fn void_endpoints_have_no_response() {
    let (_index, docs) = collect();
    let delete = docs.iter().find(|d| d.name == "删除用户").unwrap();
    assert!(delete.response.is_none());
    assert_eq!(delete.effective_headers().len(), 0, "没有请求体时不补 Content-Type");
}
