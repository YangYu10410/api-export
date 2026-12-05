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
