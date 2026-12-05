//! Spring 语义回归：常量、动词并集、路径合并。

use api_export::java::TypeIndex;
use api_export::model::{ApiDoc, HttpMethod};
use api_export::spring::{combine_paths, Spring, SpringOptions};

fn analyze(sources: &[(&str, &str)], fqn: &str) -> (Vec<ApiDoc>, Vec<String>) {
    let sources: Vec<(String, String)> =
        sources.iter().map(|(path, source)| (path.to_string(), source.to_string())).collect();
    let index = TypeIndex::build_from_sources(&sources);
    let options = SpringOptions::default();
    let spring = Spring::new(&index, &options);
    let class = index.by_fqn(fqn).expect("controller");
    spring.collect_with_warnings(class)
}

fn methods_at<'a>(docs: &'a [ApiDoc], path: &str) -> Vec<HttpMethod> {
    docs.iter().filter(|doc| doc.path == path).map(|doc| doc.method).collect()
}

#[test]
fn resolves_same_file_cross_file_and_interface_constants() {
    let sources = [
        (
            "/p/com/acme/ApiPaths.java",
            r#"package com.acme;

public interface ApiPaths {
    String USERS = "/users";
    String GROUPS = "/groups";
}
"#,
        ),
        (
            "/p/com/acme/Ctl.java",
            r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class Ctl {
    private static final String BASE = "/v1";

    @GetMapping(BASE + "/items")
    public String items() { return ""; }

    @GetMapping(ApiPaths.USERS)
    public String users() { return ""; }

    @GetMapping({ApiPaths.USERS, ApiPaths.GROUPS})
    public String both() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    let paths: Vec<&str> = docs.iter().map(|doc| doc.path.as_str()).collect();
    assert!(paths.contains(&"/api/v1/items"), "{paths:?}");
    assert_eq!(paths.iter().filter(|path| **path == "/api/users").count(), 2, "{paths:?}");
    assert!(paths.contains(&"/api/groups"), "{paths:?}");
}

#[test]
fn unresolved_constant_skips_endpoint_with_warning() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class Ctl {
    @GetMapping(MISSING)
    public String broken() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(docs.is_empty(), "{docs:?}");
    assert!(warnings.iter().any(|warning| warning.contains("MISSING")), "{warnings:?}");
}

#[test]
fn unresolved_class_constant_skips_controller_with_warning() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping(MISSING)
public class Ctl {
    @GetMapping("/users")
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(docs.is_empty(), "{docs:?}");
    assert!(warnings.iter().any(|warning| warning.contains("MISSING")), "{warnings:?}");
}

#[test]
fn class_and_method_verbs_are_union_deduplicated_in_class_order() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping(value = "/api", method = RequestMethod.POST)
public class Ctl {
    @GetMapping("/get")
    public String get() { return ""; }

    @RequestMapping(value = "/both", method = {RequestMethod.GET, RequestMethod.POST})
    public String both() { return ""; }

    @PostMapping("/post")
    public String post() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(methods_at(&docs, "/api/get"), vec![HttpMethod::Post, HttpMethod::Get]);
    assert_eq!(methods_at(&docs, "/api/both"), vec![HttpMethod::Post, HttpMethod::Get]);
    assert_eq!(methods_at(&docs, "/api/post"), vec![HttpMethod::Post]);
}

#[test]
fn missing_verb_falls_back_to_post() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
public class Ctl {
    @RequestMapping("/x")
    public String x() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Post);
    assert_eq!(docs[0].path, "/x");
}

#[test]
fn paths_keep_wildcards_regex_and_are_combined() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/**")
public class Ctl {
    @GetMapping("/users/{id:[0-9]+}")
    public String one() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs[0].path, "/api/users/{id:[0-9]+}");
}

#[test]
fn resolves_named_value_and_path_attributes() {
    let sources = [
        (
            "/p/com/acme/Paths.java",
            r#"package com.acme;

public interface Paths {
    String BASE = "/api";
    String USERS = "/users";
    String GROUPS = "/groups";
}
"#,
        ),
        (
            "/p/com/acme/Ctl.java",
            r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping(value = Paths.BASE)
public class Ctl {
    @GetMapping(value = Paths.USERS)
    public String users() { return ""; }

    @GetMapping(path = Paths.GROUPS)
    public String groups() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    let paths: Vec<&str> = docs.iter().map(|doc| doc.path.as_str()).collect();
    assert!(paths.contains(&"/api/users"), "{paths:?}");
    assert!(paths.contains(&"/api/groups"), "{paths:?}");
}

#[test]
fn path_combine_table() {
    let cases = [
        ("", "", "/"),
        ("/api/", "/users", "/api/users"),
        ("/api/**", "/users/{id}", "/api/users/{id}"),
        ("/api/*", "/users", "/api/users"),
        ("/api", "/files/{*path}", "/api/files/{*path}"),
        ("/api/{id:[0-9]+}", "/x", "/api/{id:[0-9]+}/x"),
        ("/api/{id:.*}", "/x", "/api/{id:.*}/x"),
    ];
    for (class_path, method_path, expected) in cases {
        assert_eq!(combine_paths(class_path, method_path).unwrap(), expected, "{class_path} + {method_path}");
    }
    assert!(combine_paths("/**", "/users").is_err());
    assert!(combine_paths("/api/{*path}", "/users").is_err());
    assert!(combine_paths("/api/**/x", "/users").is_err());
    assert!(combine_paths("/*.html", "/x").is_err());
}

#[test]
fn inherited_interface_constant_is_resolved_without_qualifier() {
    let sources = [(
        "/p/com/acme/ApiPaths.java",
        r#"package com.acme;

interface ApiPaths {
    String USERS = "/users";
}
"#,
    ), (
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class Ctl implements ApiPaths {
    @GetMapping(USERS)
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs[0].path, "/api/users");
}

#[test]
fn class_mapping_constant_is_resolved_from_its_declaring_interface() {
    let sources = [
        (
            "/p/com/acme/Paths.java",
            r#"package com.acme;

public interface Paths {
    String BASE = "/api";
}
"#,
        ),
        (
            "/p/com/acme/Ctl.java",
            r#"package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping(Paths.BASE)
interface BaseApi {}

public class Ctl implements BaseApi {
    @GetMapping("/users")
    public String users() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs[0].path, "/api/users");
}


#[test]
fn interface_default_method_mapping_is_exported() {
    let sources = [(
        "/p/com/acme/UserController.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface UserApi {
    @GetMapping("/users/{id}")
    default String one(@PathVariable("id") long id) { return ""; }
}

@RestController
@RequestMapping("/api")
public class UserController implements UserApi {}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.UserController");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Get);
    assert_eq!(docs[0].path, "/api/users/{id}");
    assert_eq!(docs[0].path_params[0].name, "id");
}

#[test]
fn unannotated_override_inherits_interface_mapping() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface UserApi {
    @GetMapping("/users")
    String users();
}

@RestController
@RequestMapping("/api")
public class Ctl implements UserApi {
    @Override
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Get);
    assert_eq!(docs[0].path, "/api/users");
}

#[test]
fn own_mapping_wins_over_interface_mapping() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface UserApi {
    @GetMapping("/iface")
    String users();
}

@RestController
@RequestMapping("/api")
public class Ctl implements UserApi {
    @Override
    @PostMapping("/impl")
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Post);
    assert_eq!(docs[0].path, "/api/impl");
    assert!(!docs.iter().any(|doc| doc.path == "/api/iface"));
}

#[test]
fn abstract_parent_mapping_is_inherited() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

abstract class Base {
    @GetMapping("/base")
    public abstract String one();
}

@RestController
@RequestMapping("/api")
public class Ctl extends Base {
    @Override
    public String one() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/api/base");
}

#[test]
fn duplicate_interface_mapping_warns_and_uses_first() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface FirstApi {
    @GetMapping("/first")
    String one();
}

interface SecondApi {
    @GetMapping("/second")
    String one();
}

@RestController
@RequestMapping("/api")
public class Ctl implements FirstApi, SecondApi {
    @Override
    public String one() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/api/first");
    assert!(warnings.iter().any(|warning| warning.contains("多个父类/接口")), "{warnings:?}");
}

#[test]
fn inherited_overloads_are_not_merged() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface UserApi {
    @GetMapping("/one")
    String find(int id);

    @GetMapping("/all")
    String find();
}

@RestController
@RequestMapping("/api")
public class Ctl implements UserApi {
    @Override
    public String find(int id) { return ""; }

    @Override
    public String find() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    let paths: Vec<&str> = docs.iter().map(|doc| doc.path.as_str()).collect();
    assert!(paths.contains(&"/api/one"), "{paths:?}");
    assert!(paths.contains(&"/api/all"), "{paths:?}");
    assert_eq!(docs.len(), 2);
}

#[test]
fn inherited_mapping_resolves_constant_from_declaring_interface() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import org.springframework.web.bind.annotation.*;

interface ApiPaths {
    String USERS = "/users";
}

interface UserApi {
    @GetMapping(ApiPaths.USERS)
    String users();
}

@RestController
@RequestMapping("/api")
public class Ctl implements UserApi {
    @Override
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/api/users");
}


#[test]
fn inherited_method_uses_declaring_interface_for_response_types() {
    let sources = [
        (
            "/p/com/acme/api/dto/UserVO.java",
            r#"package com.acme.api.dto;

public class UserVO {
    private String name;
}
"#,
        ),
        (
            "/p/com/acme/web/UserVO.java",
            r#"package com.acme.web;

public class UserVO {
    private String wrong;
}
"#,
        ),
        (
            "/p/com/acme/api/UserApi.java",
            r#"package com.acme.api;

import com.acme.api.dto.UserVO;
import org.springframework.web.bind.annotation.*;

public interface UserApi {
    @GetMapping("/me")
    default UserVO me() { return null; }
}
"#,
        ),
        (
            "/p/com/acme/web/UserController.java",
            r#"package com.acme.web;

import com.acme.api.UserApi;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class UserController implements UserApi {}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.web.UserController");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    let response = docs[0].response.as_ref().expect("response");
    assert_eq!(response.children[0].name, "name");
}


#[test]
fn same_file_composed_annotation_is_exported() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@GetMapping
@interface MyGet {
    String[] value() default {};
}

@RestController
@RequestMapping("/api")
public class Ctl {
    @MyGet("/alias")
    public String alias() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Get);
    assert_eq!(docs[0].path, "/api/alias");
}

#[test]
fn cross_file_composed_annotation_with_alias_for_path() {
    let sources = [
        (
            "/p/com/acme/ann/MyRequest.java",
            r#"package com.acme.ann;

import java.lang.annotation.*;
import org.springframework.core.annotation.AliasFor;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@RequestMapping(method = RequestMethod.GET)
public @interface MyRequest {
    @AliasFor(annotation = RequestMapping.class, attribute = "path")
    String[] uri() default {};
}
"#,
        ),
        (
            "/p/com/acme/Ctl.java",
            r#"package com.acme;

import com.acme.ann.MyRequest;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class Ctl {
    @MyRequest(uri = "/alias")
    public String alias() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Get);
    assert_eq!(docs[0].path, "/api/alias");
}

#[test]
fn alias_for_method_is_merged_into_meta_mapping() {
    let sources = [
        (
            "/p/com/acme/ann/MyMethod.java",
            r#"package com.acme.ann;

import java.lang.annotation.*;
import org.springframework.core.annotation.AliasFor;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@RequestMapping(path = "/method")
public @interface MyMethod {
    @AliasFor(annotation = RequestMapping.class, attribute = "method")
    RequestMethod[] method() default {};
}
"#,
        ),
        (
            "/p/com/acme/Ctl.java",
            r#"package com.acme;

import com.acme.ann.MyMethod;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api")
public class Ctl {
    @MyMethod(method = RequestMethod.POST)
    public String post() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Post);
    assert_eq!(docs[0].path, "/api/method");
}

#[test]
fn class_level_composed_annotation_is_exported() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.TYPE)
@Retention(RetentionPolicy.RUNTIME)
@RequestMapping
@interface MyController {
    String[] value() default {};
}

@RestController
@MyController("/api")
public class Ctl {
    @GetMapping("/users")
    public String users() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/api/users");
}

#[test]
fn non_mapping_annotation_is_ignored() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target({ElementType.TYPE, ElementType.METHOD})
@Retention(RetentionPolicy.RUNTIME)
@interface Marker {}

@RestController
public class Ctl {
    @Marker
    public String notEndpoint() { return ""; }

    @GetMapping("/x")
    public String x() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/x");
}

#[test]
fn nested_composed_annotation_is_resolved() {
    let sources = [(
        "/p/com/acme/Ctl.java",
        r#"package com.acme;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@GetMapping
@interface MyGet {
    String[] value() default {};
}

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@MyGet
@interface NestedGet {
    String[] value() default {};
}

@RestController
@RequestMapping("/api")
public class Ctl {
    @NestedGet("/nested")
    public String nested() { return ""; }
}
"#,
    )];
    let (docs, warnings) = analyze(&sources, "com.acme.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].method, HttpMethod::Get);
    assert_eq!(docs[0].path, "/api/nested");
}


#[test]
fn composed_annotation_meta_constant_uses_declaration_context() {
    let sources = [
        (
            "/p/com/acme/ann/Paths.java",
            r#"package com.acme.ann;

public interface Paths {
    String BASE = "/base";
}
"#,
        ),
        (
            "/p/com/acme/ann/MyRequest.java",
            r#"package com.acme.ann;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@RequestMapping(Paths.BASE)
public @interface MyRequest {}
"#,
        ),
        (
            "/p/com/acme/web/Ctl.java",
            r#"package com.acme.web;

import com.acme.ann.MyRequest;
import org.springframework.web.bind.annotation.*;

@RestController
public class Ctl {
    @MyRequest
    public String x() { return ""; }
}
"#,
        ),
    ];
    let (docs, warnings) = analyze(&sources, "com.acme.web.Ctl");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].path, "/base");
}
