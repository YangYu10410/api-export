//! 设置项与私有存储。
//!
//! 设置项来自 `settings.schema.json`（用户在 Settings › Plugins › API Export 里改），
//! YAPI Token 单独存插件 storage，不进设置文件。

use openidea_plugin::{Error, Project};
use openidea_plugin::host::{self, storage};

/// Token 在 storage 里的键。
pub const TOKEN_KEY: &str = "yapiToken";
/// Output 面板的通道名。
pub const OUTPUT_CHANNEL: &str = "API Export";
/// Markdown 默认输出目录。
pub const DEFAULT_MARKDOWN_DIR: &str = "docs";
pub const DEFAULT_OPENAPI_DIR: &str = "openapi";
pub const DEFAULT_POSTMAN_DIR: &str = "postman";
pub const DEFAULT_HTTP_DIR: &str = "http";
pub const DEFAULT_API_TITLE: &str = "API Export";
pub const DEFAULT_API_VERSION: &str = "1.0.0";
/// 默认展开深度。
pub const DEFAULT_MAX_DEPTH: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub yapi_server: String,
    pub switch_notice: bool,
    pub markdown_dir: String,
    pub open_after_export: bool,
    /// 面板导出成功后是否打开最后写入的文件。
    pub panel_open_after_export: bool,
    pub max_depth: usize,
    pub controller_annotations: Vec<String>,
    /// 用户配置的类型结构 JSON（`typeShapes` 设置项原文）。
    pub type_shapes: String,
    /// 接口服务器地址，例如 `http://localhost:8080`。
    pub server_base_url: String,
    /// Spring context-path，例如 `/api`。
    pub context_path: String,
    pub api_title: String,
    pub api_version: String,
    pub openapi_dir: String,
    pub postman_dir: String,
    pub http_dir: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            yapi_server: String::new(),
            switch_notice: true,
            markdown_dir: DEFAULT_MARKDOWN_DIR.to_string(),
            open_after_export: true,
            panel_open_after_export: false,
            max_depth: DEFAULT_MAX_DEPTH,
            controller_annotations: default_annotations(),
            type_shapes: String::new(),
            server_base_url: String::new(),
            context_path: String::new(),
            api_title: DEFAULT_API_TITLE.to_string(),
            api_version: DEFAULT_API_VERSION.to_string(),
            openapi_dir: DEFAULT_OPENAPI_DIR.to_string(),
            postman_dir: DEFAULT_POSTMAN_DIR.to_string(),
            http_dir: DEFAULT_HTTP_DIR.to_string(),
        }
    }
}

impl Config {
    /// 从 IDE 设置读一份快照。缺失或非法的项回落到默认值。
    ///
    /// 用的是 SDK 的 `host::{setting, setting_bool, setting_string}`（v0.1.57 已核实）。
    pub fn load() -> Config {
        let default = Config::default();
        Config {
            yapi_server: host::setting_string("yapiServer")
                .unwrap_or_default()
                .trim()
                .trim_end_matches('/')
                .to_string(),
            switch_notice: host::setting_bool("yapiSwitchNotice").unwrap_or(default.switch_notice),
            markdown_dir: normalize_dir(
                &host::setting_string("markdownDir").unwrap_or_else(|| default.markdown_dir.clone()),
            ),
            open_after_export: host::setting_bool("markdownOpenAfterExport").unwrap_or(default.open_after_export),
            panel_open_after_export: host::setting_bool("panelOpenAfterExport")
                .unwrap_or(default.panel_open_after_export),
            max_depth: host::setting("maxDepth")
                .and_then(|raw| raw.trim().trim_matches('"').parse::<usize>().ok())
                .filter(|depth| *depth > 0)
                .unwrap_or(default.max_depth),
            controller_annotations: {
                let parsed = parse_annotations(
                    &host::setting_string("controllerAnnotations").unwrap_or_default(),
                );
                if parsed.is_empty() { default.controller_annotations } else { parsed }
            },
            type_shapes: host::setting_string("typeShapes").unwrap_or_default(),
            server_base_url: host::setting_string("serverBaseUrl")
                .unwrap_or_default()
                .trim()
                .trim_end_matches('/')
                .to_string(),
            context_path: normalize_context_path(
                &host::setting_string("contextPath").unwrap_or_default(),
            ),
            api_title: {
                let raw = host::setting_string("apiTitle").unwrap_or_default();
                if raw.trim().is_empty() { DEFAULT_API_TITLE.to_string() } else { raw.trim().to_string() }
            },
            api_version: {
                let raw = host::setting_string("apiVersion").unwrap_or_default();
                if raw.trim().is_empty() { DEFAULT_API_VERSION.to_string() } else { raw.trim().to_string() }
            },
            openapi_dir: normalize_dir_or(
                &host::setting_string("openapiDir").unwrap_or_default(),
                DEFAULT_OPENAPI_DIR,
            ),
            postman_dir: normalize_dir_or(
                &host::setting_string("postmanDir").unwrap_or_default(),
                DEFAULT_POSTMAN_DIR,
            ),
            http_dir: normalize_dir_or(
                &host::setting_string("httpDir").unwrap_or_default(),
                DEFAULT_HTTP_DIR,
            ),
        }
    }
}

fn default_annotations() -> Vec<String> {
    vec!["RestController".to_string(), "Controller".to_string()]
}

/// 规范化输出目录：统一 `/`、去掉首尾 `/`、空则用 `docs`。
pub fn normalize_dir(raw: &str) -> String {
    normalize_dir_or(raw, DEFAULT_MARKDOWN_DIR)
}

pub fn normalize_dir_or(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim().replace('\\', "/");
    let trimmed = trimmed.trim_matches('/').trim();
    if trimmed.is_empty() { fallback.to_string() } else { trimmed.to_string() }
}

/// context-path 统一成 `/api` 这种形式，空值保持空。
pub fn normalize_context_path(raw: &str) -> String {
    let trimmed = raw.trim().replace('\\', "/");
    let trimmed = trimmed.trim_matches('/');
    if trimmed.is_empty() { String::new() } else { format!("/{trimmed}") }
}

/// 用户没填 `serverBaseUrl` 时的默认地址：`http://localhost:<端口>`。
///
/// 端口取当前 Controller 所属模块的 `application.properties|yml|yaml` 里的
/// `server.port`，找不到就用 Spring Boot 默认的 8080。手动配置了地址时不会调用这里。
pub fn infer_server_base_url(project: Option<&Project>, current_file: Option<&str>) -> String {
    let port = project
        .and_then(|project| {
            config_candidates(project, current_file)
                .into_iter()
                .find_map(|path| project.read_file(&path).ok().and_then(|text| parse_server_port(&path, &text)))
        })
        .unwrap_or(DEFAULT_SERVER_PORT);
    format!("http://localhost:{port}")
}

const DEFAULT_SERVER_PORT: u16 = 8080;

/// Spring Boot 的配置文件；只认 `src/main/resources`，避免把测试资源算进来。
fn config_candidates(project: &Project, current_file: Option<&str>) -> Vec<String> {
    let mut paths = project.find_files("**/application.*", 500).unwrap_or_default();
    paths.retain(|path| {
        let path = slash(path);
        (path.ends_with(".properties") || path.ends_with(".yml") || path.ends_with(".yaml"))
            && path.contains("/src/main/resources/")
    });
    sort_candidates(&mut paths, current_file);
    paths
}

fn sort_candidates(paths: &mut [String], current_file: Option<&str>) {
    paths.sort_by(|a, b| rank(a, current_file).cmp(&rank(b, current_file)));
}

/// 当前文件所属模块优先，其次 properties → yml → yaml，再按路径长度。
fn rank(path: &str, current_file: Option<&str>) -> (bool, u8, usize, String) {
    let path = slash(path);
    let module = path.split("/src/main/resources/").next().unwrap_or_default();
    let same_module = current_file
        .map(|file| slash(file).starts_with(&format!("{module}/")))
        .unwrap_or(false);
    let format = if path.ends_with(".properties") { 0 } else if path.ends_with(".yml") { 1 } else { 2 };
    (!same_module, format, path.len(), path)
}

fn parse_server_port(path: &str, text: &str) -> Option<u16> {
    if path.ends_with(".properties") { properties_port(text) } else { yaml_port(text) }
}

fn properties_port(text: &str) -> Option<u16> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else { continue };
        if key.trim() == "server.port" {
            if let Some(port) = parse_port(value) {
                return Some(port);
            }
        }
    }
    None
}

fn yaml_port(text: &str) -> Option<u16> {
    let value: serde_json::Value = yaml_serde::from_str(text).ok()?;
    value
        .get("server")
        .and_then(|server| server.get("port"))
        .and_then(port_value)
        .or_else(|| value.get("server.port").and_then(port_value))
}

fn port_value(value: &serde_json::Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .or_else(|| value.as_str().and_then(parse_port))
}

fn parse_port(raw: &str) -> Option<u16> {
    raw.trim().trim_matches(['"', '\'']).trim().parse::<u16>().ok().filter(|port| *port > 0)
}

fn slash(path: &str) -> String {
    path.replace('\\', "/")
}

/// 解析 `@RestController,@Controller`；去掉 `@` 与前后的空白，空项忽略。
pub fn parse_annotations(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .map(|item| item.trim_start_matches('@').trim())
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 把项目相对路径拼成绝对路径（统一用 `/`）。
///
/// 绝对路径判定分两种：
/// - 带盘符（`D:/x`）在任何平台都是绝对路径，直接返回；
/// - 以 `/` 开头只有在根目录本身也是 POSIX 绝对路径（`/home/u/p`）时才当绝对路径。
///   Windows 下用户填 `/docs/a.md` 表示"项目内的 docs/a.md"，必须拼到根目录后面，
///   否则会得到一个没有盘符、`write_file` 写不进去的路径。
pub fn project_path(root: &str, relative: &str) -> String {
    let relative = relative.trim();
    let root = root.trim_end_matches(['/', '\\']);
    let has_drive = relative.chars().nth(1) == Some(':');
    let posix_absolute = relative.starts_with('/') && root.starts_with('/');
    if has_drive || posix_absolute {
        return relative.replace('\\', "/");
    }
    let relative = relative.trim_start_matches(['/', '\\']);
    format!("{root}/{relative}").replace('\\', "/")
}

/// 读取已保存的 Token。
pub fn token() -> Option<String> {
    storage::get(TOKEN_KEY).ok().flatten().map(|raw| raw.trim().to_string()).filter(|raw| !raw.is_empty())
}

/// 保存 Token（覆盖）。
pub fn save_token(raw: &str) -> Result<(), Error> {
    storage::set(TOKEN_KEY, raw.trim())
}

/// 清空 Token。
pub fn clear_token() -> Result<(), Error> {
    storage::delete(TOKEN_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_server_port_from_properties() {
        assert_eq!(properties_port("server.port=8081"), Some(8081));
        assert_eq!(properties_port("# 注释\nserver.port : 9090"), Some(9090));
        assert_eq!(properties_port("server.port=0"), None);
        assert_eq!(properties_port("server.port=${PORT:8081}"), None);
    }

    #[test]
    fn reads_server_port_from_yaml() {
        assert_eq!(yaml_port("server:\n  port: 8082\n"), Some(8082));
        assert_eq!(yaml_port("server:\n  port: \"8083\"\n"), Some(8083));
        assert_eq!(yaml_port("server.port: 8084\n"), Some(8084));
        assert_eq!(yaml_port("server:\n  name: x\n"), None);
    }

    #[test]
    fn defaults_to_localhost_8080_without_a_project() {
        assert_eq!(infer_server_base_url(None, None), "http://localhost:8080");
    }

    #[test]
    fn prefers_the_config_of_the_current_module() {
        let mut paths = vec![
            "D:/p/common/src/main/resources/application.properties".to_string(),
            "D:/p/admin/src/main/resources/application.yml".to_string(),
        ];
        sort_candidates(&mut paths, Some("D:/p/admin/src/main/java/A.java"));
        assert!(paths[0].contains("/admin/"), "应优先当前模块：{paths:?}");
    }

    #[test]
    fn normalizes_directories() {
        assert_eq!(normalize_dir(""), "docs");
        assert_eq!(normalize_dir("  "), "docs");
        assert_eq!(normalize_dir("/docs/"), "docs");
        assert_eq!(normalize_dir("doc\\api"), "doc/api");
    }

    #[test]
    fn parses_annotation_lists() {
        assert_eq!(parse_annotations("@RestController,@Controller"), vec!["RestController", "Controller"]);
        assert_eq!(parse_annotations(" RestController , , Controller "), vec!["RestController", "Controller"]);
        assert!(parse_annotations("").is_empty());
    }

    #[test]
    fn joins_project_paths() {
        assert_eq!(project_path("D:\\proj", "docs/a.md"), "D:/proj/docs/a.md");
        assert_eq!(project_path("D:/proj/", "/docs/a.md"), "D:/proj/docs/a.md");
        assert_eq!(project_path("D:/proj", "D:/other/a.md"), "D:/other/a.md");
        assert_eq!(project_path("/home/u/p", "a.md"), "/home/u/p/a.md");
    }
}
