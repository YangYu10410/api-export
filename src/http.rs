//! URL 与 HTTP 请求辅助。

use crate::config::Config;
use crate::model::{ApiDoc, Param};
use crate::schema;

/// 配置里的服务器地址 + context-path；没配置时返回空串。
pub fn server_url(config: &Config) -> String {
    let base = config.server_base_url.trim_end_matches('/');
    if base.is_empty() {
        return String::new();
    }
    let context = config.context_path.trim_end_matches('/');
    format!("{base}{context}")
}

/// 完整接口 URL；服务器没配置时退化成接口路径。
pub fn full_url(config: &Config, path: &str) -> String {
    let base = server_url(config);
    let path = path.trim();
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    if base.is_empty() { path } else { format!("{base}{path}") }
}

/// 生成一条 cURL 命令。
pub fn curl(doc: &ApiDoc, config: &Config) -> String {
    let mut url = full_url(config, &doc.path);
    url = replace_path_vars(url, &doc.path_params);
    if !doc.query.is_empty() {
        let mut pairs = Vec::new();
        for param in &doc.query {
            pairs.push(format!("{}={}", url_encode(&param.name), url_encode(&param.value)));
        }
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&pairs.join("&"));
    }

    let mut lines = vec![format!("curl -X {} '{}'", doc.method.as_str(), escape_single(&url))];
    let multipart = doc.is_multipart();
    for header in doc.effective_headers() {
        if multipart && header.name.eq_ignore_ascii_case("content-type") {
            continue;
        }
        lines.push(format!("  -H '{}: {}'", escape_single(&header.name), escape_single(&header.value)));
    }

    if let Some(body) = &doc.body {
        lines.push(format!("  --data-raw '{}'", escape_single(&schema::demo_json(body))));
    } else if multipart {
        for param in &doc.form {
            let value = if param.is_file {
                if param.value.is_empty() { format!("@<{}>", param.name) } else { format!("@{}", param.value) }
            } else {
                param.value.clone()
            };
            lines.push(format!("  -F '{}={}'", escape_single(&param.name), escape_single(&value)));
        }
    } else if !doc.form.is_empty() {
        for param in &doc.form {
            lines.push(format!(
                "  --data-urlencode '{}={}'",
                escape_single(&param.name),
                escape_single(&param.value)
            ));
        }
    }

    lines.join(" \\\n")
}

/// 生成 IDE HTTP Client 的 .http 文件内容。
pub fn http_file(docs: &[ApiDoc], config: &Config) -> String {
    let mut out = format!("@baseUrl = {}\n@token = \n", server_url(config));
    for doc in docs {
        let name = if doc.name.trim().is_empty() {
            format!("{} {}", doc.method.as_str(), doc.path)
        } else {
            doc.name.trim().to_string()
        };
        let mut path = replace_path_vars(doc.path.clone(), &doc.path_params);
        if !doc.query.is_empty() {
            let pairs: Vec<String> = doc
                .query
                .iter()
                .map(|param| format!("{}={}", url_encode(&param.name), url_encode(&param.value)))
                .collect();
            path.push(if path.contains('?') { '&' } else { '?' });
            path.push_str(&pairs.join("&"));
        }
        out.push_str(&format!("\n### {name}\n{} {{{{baseUrl}}}}{path}\n", doc.method.as_str()));
        let multipart = doc.is_multipart();
        for header in doc.effective_headers() {
            if multipart && header.name.eq_ignore_ascii_case("content-type") {
                continue;
            }
            out.push_str(&format!("{}: {}\n", header.name, header.value));
        }
        if let Some(body) = &doc.body {
            out.push('\n');
            out.push_str(&schema::demo_json(body));
            out.push('\n');
        } else if multipart {
            out.push_str("\n# multipart/form-data：请在 HTTP Client 里补文件字段\n");
            for param in &doc.form {
                if !param.is_file {
                    out.push_str(&format!("{}={}\n", param.name, param.value));
                }
            }
        } else if !doc.form.is_empty() {
            out.push('\n');
            let body = doc
                .form
                .iter()
                .map(|param| format!("{}={}", param.name, param.value))
                .collect::<Vec<_>>()
                .join("&");
            out.push_str(&body);
            out.push('\n');
        }
    }
    out
}

fn replace_path_vars(mut url: String, params: &[Param]) -> String {
    for param in params {
        if param.value.is_empty() {
            continue;
        }
        let mut out = String::new();
        let mut rest = url.as_str();
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let Some(end) = rest[start..].find('}') else {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let inner = &rest[start + 1..start + end];
            let name = inner.split(':').next().unwrap_or(inner).trim_start_matches('*');
            if name == param.name {
                out.push_str(&param.value);
            } else {
                out.push_str(&rest[start..=start + end]);
            }
            rest = &rest[start + end + 1..];
        }
        out.push_str(rest);
        url = out;
    }
    url
}

fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn escape_single(value: &str) -> String {
    value.replace('\'', "'\\''")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ApiDoc, Field, HttpMethod, Kind, Param};

    fn doc() -> ApiDoc {
        ApiDoc {
            path: "/users/{id}".to_string(),
            method: HttpMethod::Get,
            path_params: vec![Param {
                name: "id".to_string(),
                value: "1".to_string(),
                kind: Kind::Long,
                ..Param::default()
            }],
            query: vec![Param {
                name: "verbose".to_string(),
                value: "true".to_string(),
                kind: Kind::Boolean,
                ..Param::default()
            }],
            headers: vec![Param::new("X-Trace").with_value("abc")],
            ..ApiDoc::default()
        }
    }

    #[test]
    fn renders_curl_with_path_query_and_headers() {
        let config = Config {
            server_base_url: "http://localhost:8080".to_string(),
            context_path: "/api".to_string(),
            ..Config::default()
        };
        let text = curl(&doc(), &config);
        assert!(text.contains("curl -X GET 'http://localhost:8080/api/users/1?verbose=true'"), "{text}");
        assert!(text.contains("-H 'X-Trace: abc'"));
    }

    #[test]
    fn renders_http_file() {
        let config = Config {
            server_base_url: "http://localhost:8080".to_string(),
            context_path: "/api".to_string(),
            ..Config::default()
        };
        let text = http_file(&[doc()], &config);
        assert!(text.contains("@baseUrl = http://localhost:8080/api"), "{text}");
        assert!(text.contains("### 查询用户") || text.contains("### GET /users/{id}"), "{text}");
        assert!(text.contains("GET {{baseUrl}}/users/1?verbose=true"), "{text}");
        assert!(text.contains("X-Trace: abc"), "{text}");
    }

    #[test]
    fn renders_curl_json_body() {
        let mut value = doc();
        value.method = HttpMethod::Post;
        value.path = "/users".to_string();
        value.path_params.clear();
        value.body = Some(Field::object("", vec![Field::new("name", Kind::String)]));
        let config = Config {
            server_base_url: "http://localhost:8080".to_string(),
            ..Config::default()
        };
        let text = curl(&value, &config);
        assert!(text.contains("--data-raw '{"), "{text}");
        assert!(text.contains("Content-Type: application/json"));
    }
}
