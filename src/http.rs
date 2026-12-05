//! URL 与 HTTP 请求辅助。

use crate::config::Config;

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
