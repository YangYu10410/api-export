//! API Export for OpenIDEA。
//!
//! 插件入口只做四件事：读上下文、收集 `.java`、调用纯逻辑模块、把结果写到项目或 YAPI。
//! 解析、映射、渲染、请求体构造都在各自模块里，不依赖 IDE，便于单测。
//!
//! 命令：
//! - `export-markdown` / `export-markdown-all`
//! - `export-yapi` / `export-yapi-all`
//! - `set-yapi-token`
//!
//! 行为契约见 `docs/SPEC.md`。
//!
//! # SDK 签名（已对 `openidea-plugin` v0.1.57 源码核实并通过编译）
//!
//! - `Project::{root, find_files(&str, u32), read_file, write_file}`；
//! - `host::{begin_task, input, notify, open_editor, output_append, fetch}`、
//!   `host::{setting, setting_bool, setting_string, setting_number}`、`host::locale() -> String`；
//! - `Task::{report(u32, Option<u32>, Option<&str>), is_cancelled}`；
//! - `HttpRequest::{get, post, header}` + `timeout_ms: Option<u32>`、`HttpResponse::text()`；
//! - `Error` 变体 `Denied` / `NotFound` / `Invalid` / `Failed` 都是 `String` 负载；
//! - `register_plugin!` 只导出 `Plugin`（views / providers 未用到）。

pub mod config;
pub mod constant;
pub mod http;
pub mod java;
pub mod labels;
pub mod markdown;
pub mod menu;
pub mod model;
pub mod openapi;
pub mod postman;
pub mod resolve;
pub mod schema;
pub mod spring;
pub mod type_shape;
pub mod yapi;

use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use openidea_plugin::host;
use openidea_plugin::views::{self, Body, View, ViewEvent, Viewport};
use openidea_plugin::{
    Context, Error, Event, EventKind, HttpRequest, Invocation, LogLevel, NotificationAction, NotificationLevel,
    Plugin, Project, Task, register_plugin,
};
use serde_json::{Value, json};

use config::Config;
use java::{ClassInfo, TypeIndex, Unit, parse_unit};
use model::{Annotation, ApiDoc, ArgValue, TypeRef};

/// 一次最多扫描的 `.java` 文件数。
const MAX_FILES: u32 = 20_000;
/// 超过这个大小的文件不解析。
const MAX_FILE_BYTES: usize = 1 << 20;
/// 建索引时最多读入的 Java 源码总量。
///
/// 每次插件调用都有 CPU（wasm fuel）与内存上限：`host::begin_task` 打开任务后，
/// 命令预算从 5 s 放宽到 60 s、fuel 按比例放大并在每次 `Task::report` 续期。
/// 全项目导出需要整库索引，给足 64 MiB；「当前 Controller」那条路径不靠这个预算，
/// 它只读依赖闭包（见 [`read_closure`]）。
const INDEX_BUDGET_BYTES: usize = 64 << 20;

/// 「当前 Controller」闭包里最多读多少个文件。
const CLOSURE_MAX_FILES: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 只处理当前编辑器里的文件。
    Current,
    /// 处理整个项目。
    Project,
}

/// 面板的 view id，必须和 `plugin.toml` 里的 `[[contributes.views]].id` 一致。
const VIEW_ID: &str = "picker";

/// 一组接口：(Controller 简单类名, 类描述, 接口列表)。
type Group = (String, String, Vec<ApiDoc>);

#[derive(Default)]
pub struct ApiExport {
    /// 最近一次「选择接口导出」分析出来的接口，面板从这里渲染。
    pending: Vec<Group>,
    /// 载入面板时所在的源文件；面板导出 OpenAPI/Postman 时按它推断服务器端口。
    pending_file: Option<String>,
}

struct Analysis {
    project: Project,
    config: Config,
    groups: Vec<Group>,
}

/// 一次源码扫描的结果。
struct Scan {
    sources: Vec<(String, String)>,
    /// 项目里匹配到的 `.java` 总数。
    total: usize,
    /// 实际读入的字节数。
    bytes: usize,
    /// 是否因为预算用尽或用户取消而提前停止。
    truncated: bool,
}

impl Plugin for ApiExport {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        // 没有 events 权限时仍让插件启动，只是设置页改动要重启才生效。
        let _ = host::subscribe(EventKind::SettingsChanged);
        menu::apply();
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        if events
            .iter()
            .any(|event| matches!(event, Event::Other { kind, .. } if kind.as_str() == "settings-changed"))
        {
            menu::apply();
        }
    }

    fn run_command(&mut self, id: &str, ctx: &Invocation, arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "export-markdown" => export_markdown(ctx, Scope::Current),
            "export-markdown-all" => export_markdown(ctx, Scope::Project),
            "export-current-markdown" => export_current_markdown(ctx),
            "export-current-yapi" => export_current_yapi(ctx),
            "export-current-openapi" => export_current_file(ctx, CurrentFileKind::OpenApiJson),
            "export-current-openapi-yaml" => export_current_file(ctx, CurrentFileKind::OpenApiYaml),
            "export-current-postman" => export_current_file(ctx, CurrentFileKind::Postman),
            "copy-current-openapi" => copy_current_definition(ctx, CurrentCopyKind::OpenApiJson),
            "copy-current-openapi-yaml" => copy_current_definition(ctx, CurrentCopyKind::OpenApiYaml),
            "copy-current-postman" => copy_current_definition(ctx, CurrentCopyKind::Postman),
            "copy-api-path" => copy_at_caret(ctx, CopyKind::Path),
            "copy-api-url" => copy_at_caret(ctx, CopyKind::Url),
            "copy-api-curl" => copy_at_caret(ctx, CopyKind::Curl),
            "generate-http" => generate_http(ctx),
            "export-selected" => self.open_picker(ctx),
            "export-yapi" => push_yapi(ctx, Scope::Current),
            "export-yapi-all" => push_yapi(ctx, Scope::Project),
            "export-openapi" => export_openapi(ctx, Scope::Current, OpenApiFormat::Json),
            "export-openapi-all" => export_openapi(ctx, Scope::Project, OpenApiFormat::Json),
            "export-openapi-yaml" => export_openapi(ctx, Scope::Current, OpenApiFormat::Yaml),
            "export-openapi-yaml-all" => export_openapi(ctx, Scope::Project, OpenApiFormat::Yaml),
            "export-postman" => export_postman(ctx, Scope::Current),
            "export-postman-all" => export_postman(ctx, Scope::Project),
            "set-yapi-token" => set_token(),
            "open-url" => open_link(arg),
            "open-file" => open_file(arg),
            other => Err(Error::NotFound(format!("command {other}"))),
        }
    }
}

/// 没配置 `serverBaseUrl` 时，用 `http://localhost:<项目 application.* 的 server.port>`。
///
/// 用户手动配置了地址就原样使用；这里只在为空时补默认值。
fn config_with_server(ctx: &Invocation) -> Config {
    let project = ctx.project();
    let current = ctx.editor().map(|editor| editor.path());
    config_with_server_for(project.as_ref(), current.as_deref())
}

/// 同 [`config_with_server`]，但允许指定源文件：面板拿到焦点后 `ctx.editor()`
/// 可能已经不是原来的 Controller，用载入面板时记下的文件推断端口。
fn config_with_server_for(project: Option<&Project>, current: Option<&str>) -> Config {
    let mut config = Config::load();
    if config.server_base_url.is_empty() {
        config.server_base_url = config::infer_server_base_url(project, current);
        log_line(&format!("未配置服务器地址，使用 {}", config.server_base_url));
    }
    config
}

register_plugin!(ApiExport, views);

// ============================ 命令实现 ============================

fn export_markdown(ctx: &Invocation, scope: Scope) -> Result<Option<String>, Error> {
    let config = Config::load();
    // 先开任务再索引：任务打开后单次调用的 CPU 预算才按 60 s 背景预算放大，
    // 并且每次 `Task::report` 都会续期。把索引放在 begin_task 之前，
    // 大项目必然撞上 5e9 fuel 的裸调用上限（IDE 会直接 kill 实例）。
    let task = host::begin_task("API Export: 分析项目", true);
    let Some(analysis) = analyze(ctx, scope, config, &task)? else {
        return Ok(Some("未找到可导出的接口。".to_string()));
    };
    let labels = labels::Labels::current();
    let root = analysis.project.root()?;

    if scope == Scope::Project {
        return export_markdown_all(&analysis, &root, labels, &task);
    }

    // 一个 `.java` 里可能有多个 Controller；只导第一个会静默丢掉其余接口，
    // 所以多 Controller 时不弹输入框，直接全部写进 markdownDir。
    if analysis.groups.len() > 1 {
        let mut written = 0usize;
        let mut failed = 0usize;
        for (controller, desc, docs) in &analysis.groups {
            match write_group(&analysis, &root, labels, controller, desc, docs) {
                Ok(relative) => {
                    written += 1;
                    log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
                }
                Err(error) => {
                    failed += 1;
                    log_line(&format!("✗ {controller}: {error}"));
                }
            }
        }
        let body = if failed == 0 {
            format!(
                "该文件包含 {} 个 Controller，已导出 {written} 个文件到 {}。",
                analysis.groups.len(),
                analysis.config.markdown_dir
            )
        } else {
            format!("{written} 个成功，{failed} 个失败；详情见 Output › API Export。")
        };
        let level = if failed == 0 { NotificationLevel::Info } else { NotificationLevel::Warning };
        host::notify(level, "API Export", &body);
        return Ok(Some(body));
    }

    let (controller, desc, docs) = analysis
        .groups
        .first()
        .cloned()
        .ok_or_else(|| invalid("未找到可导出的接口。"))?;

    let stem = markdown::file_stem(&desc, &controller);
    let default_relative = format!("{}/{}.md", analysis.config.markdown_dir, stem);
    let Some(relative) = host::input("导出路径（项目相对路径，也可填绝对路径）", Some(default_relative.as_str()))? else {
        return Ok(None);
    };
    let relative = relative.trim().to_string();
    if relative.is_empty() {
        return Err(invalid("导出路径不能为空。"));
    }

    let target = config::project_path(&root, &relative);
    let content = markdown::render_file(&controller, &docs, labels);
    analysis.project.write_file(&target, &content).map_err(|error| {
        Error::Failed(format!("无法写入 {target}（文件可能已打开且有未保存修改）：{error}"))
    })?;

    let body = format!("已导出到：{relative}");
    announce_file(NotificationLevel::Info, &body, &target);
    if analysis.config.open_after_export {
        let _ = host::open_editor(&target, None);
    }
    Ok(Some(body))
}

#[derive(Clone, Copy)]
enum OpenApiFormat {
    Json,
    Yaml,
}

impl OpenApiFormat {
    fn extension(self) -> &'static str {
        match self {
            OpenApiFormat::Json => "json",
            OpenApiFormat::Yaml => "yaml",
        }
    }

    fn render(self, groups: &[(String, String, Vec<ApiDoc>)], config: &Config) -> String {
        match self {
            OpenApiFormat::Json => openapi::to_json_pretty(groups, config),
            OpenApiFormat::Yaml => openapi::to_yaml(groups, config),
        }
    }
}

fn export_openapi(ctx: &Invocation, scope: Scope, format: OpenApiFormat) -> Result<Option<String>, Error> {
    let config = config_with_server(ctx);
    let task = host::begin_task("API Export: 导出 OpenAPI", true);
    let Some(analysis) = analyze(ctx, scope, config, &task)? else {
        return Ok(Some("未找到可导出的接口。".to_string()));
    };
    let root = analysis.project.root()?;
    let extension = format.extension();
    let relative = if scope == Scope::Project || analysis.groups.len() != 1 {
        format!("{}/openapi.{extension}", analysis.config.openapi_dir)
    } else {
        let (controller, desc, _) = &analysis.groups[0];
        let stem = markdown::file_stem(desc, controller);
        format!("{}/{}.{extension}", analysis.config.openapi_dir, stem)
    };
    let target = config::project_path(&root, &relative);
    let content = format.render(&analysis.groups, &analysis.config);
    analysis.project.write_file(&target, &content).map_err(|error| {
        Error::Failed(format!("无法写入 {target}（文件可能已打开且有未保存修改）：{error}"))
    })?;
    let body = format!("已导出 OpenAPI {extension} 到：{relative}");
    announce_file(NotificationLevel::Info, &body, &target);
    if analysis.config.open_after_export {
        let _ = host::open_editor(&target, None);
    }
    Ok(Some(body))
}

fn export_postman(ctx: &Invocation, scope: Scope) -> Result<Option<String>, Error> {
    let config = config_with_server(ctx);
    let task = host::begin_task("API Export: 导出 Postman", true);
    let Some(analysis) = analyze(ctx, scope, config, &task)? else {
        return Ok(Some("未找到可导出的接口。".to_string()));
    };
    let root = analysis.project.root()?;
    let relative = if scope == Scope::Project || analysis.groups.len() != 1 {
        format!("{}/collection.json", analysis.config.postman_dir)
    } else {
        let (controller, desc, _) = &analysis.groups[0];
        let stem = markdown::file_stem(desc, controller);
        format!("{}/{}.postman_collection.json", analysis.config.postman_dir, stem)
    };
    let target = config::project_path(&root, &relative);
    let content = postman::to_json_pretty(&analysis.groups, &analysis.config);
    analysis.project.write_file(&target, &content).map_err(|error| {
        Error::Failed(format!("无法写入 {target}（文件可能已打开且有未保存修改）：{error}"))
    })?;
    let body = format!("已导出 Postman Collection 到：{relative}");
    announce_file(NotificationLevel::Info, &body, &target);
    if analysis.config.open_after_export {
        let _ = host::open_editor(&target, None);
    }
    Ok(Some(body))
}

/// 把一个 Controller 渲染并写进 `markdownDir/<文件名>.md`，返回项目相对路径。
fn write_group(
    analysis: &Analysis,
    root: &str,
    labels: &labels::Labels,
    controller: &str,
    desc: &str,
    docs: &[ApiDoc],
) -> Result<String, Error> {
    let stem = markdown::file_stem(desc, controller);
    let relative = format!("{}/{}.md", analysis.config.markdown_dir, stem);
    let target = config::project_path(root, &relative);
    let content = markdown::render_file(controller, docs, labels);
    analysis.project.write_file(&target, &content)?;
    Ok(relative)
}

/// 全项目导出的结果文案：有失败时按 SPEC §5.3 明确写出失败数。
fn export_summary(written: usize, failed: usize, total: usize, endpoints: usize) -> String {
    if failed == 0 {
        format!("共 {total} 个 Controller、{endpoints} 个接口，写入 {written} 个文件。")
    } else {
        format!("{written} 个成功，{failed} 个失败；详情见 Output › API Export。")
    }
}

fn export_markdown_all(
    analysis: &Analysis,
    root: &str,
    labels: &labels::Labels,
    task: &Task,
) -> Result<Option<String>, Error> {
    let total = analysis.groups.len() as u32;
    let mut written = 0usize;
    let mut failed = 0usize;
    let mut last_target = String::new();
    let mut endpoints = 0usize;

    for (position, (controller, desc, docs)) in analysis.groups.iter().enumerate() {
        if task.is_cancelled() {
            break;
        }
        task.report(position as u32, Some(total), Some(controller.as_str()));
        endpoints += docs.len();

        match write_group(analysis, root, labels, controller, desc, docs) {
            Ok(relative) => {
                written += 1;
                last_target = config::project_path(root, &relative);
                log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
            }
            Err(error) => {
                failed += 1;
                log_line(&format!("✗ {controller}: {error}"));
            }
        }
    }

    // 进度从 0 记起，循环结束时补一次满格，否则进度条永远差最后一格。
    if !task.is_cancelled() {
        task.report(total, Some(total), None);
    }

    let body = export_summary(written, failed, total as usize, endpoints);
    let level = if failed == 0 { NotificationLevel::Info } else { NotificationLevel::Warning };
    if failed == 0 && written == 1 {
        announce_file(level, &body, &last_target);
    } else {
        host::notify(level, "API Export", &body);
    }
    Ok(Some(body))
}

/// 面板里的接口列表：`Ctrl+Alt+E` 载入后在这里勾选导出。
///
/// 用 `Body::Html` 自己画，而不是 `host::pick_many`：原生对话框在部分 IDE 上会卡在
/// "waiting for your answer in another window"，而且不能筛选、不能调大小。
impl ApiExport {
    /// Ctrl+Alt+E：分析当前文件 → 接口放进面板 → 把面板拉到前面。
    fn open_picker(&mut self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let config = Config::load();
        let task = host::begin_task("API Export: 分析当前文件", true);
        let Some(analysis) = analyze(ctx, Scope::Current, config, &task)? else {
            return Ok(Some("当前文件里没有可导出的接口。".to_string()));
        };
        self.pending = analysis.groups;
        self.pending_file = ctx.editor().map(|editor| editor.path());
        let count: usize = self.pending.iter().map(|(_, _, docs)| docs.len()).sum();
        if count == 0 {
            self.pending.clear();
            self.pending_file = None;
            return Ok(Some("当前文件里没有可导出的接口。".to_string()));
        }
        host::reveal_view(VIEW_ID)?;
        // 面板已经开着时 `reveal_view` 只是把它提到前面，**不会重新渲染**，
        // 于是界面还停在上一次渲染的内容（通常是空状态）。必须显式刷新。
        host::refresh_view(VIEW_ID);
        let body = format!("已载入 {count} 个接口，在「API Export」面板里勾选后导出。");
        log_line(&body);
        Ok(Some(body))
    }

    /// 面板里点了导出按钮：按扁平下标取选中的接口，按 `target` 导出。
    fn export_picked(&self, ctx: &Invocation, target: &str, picked: &[usize]) -> Result<String, Error> {
        let Some(project) = ctx.project() else {
            return Ok("请先打开一个项目。".to_string());
        };
        let task = host::begin_task("API Export: 导出选中接口", true);
        // OpenAPI/Postman 的 servers/baseUrl 需要推断服务器地址；Markdown/YAPI 不需要。
        let config = if matches!(target, "openapi-json" | "openapi-yaml" | "postman") {
            config_with_server_for(Some(&project), self.pending_file.as_deref())
        } else {
            Config::load()
        };
        let analysis = Analysis { project, config, groups: filter_groups(&self.pending, picked) };
        if analysis.groups.is_empty() {
            return Ok("没有勾选任何接口。".to_string());
        }
        let labels = labels::Labels::current();
        let root = analysis.project.root()?;
        let mut written = 0usize;
        let mut write_failed = 0usize;
        let mut endpoints = 0usize;
        let mut last_target = String::new();

        if target == "markdown" {
            for (controller, desc, docs) in &analysis.groups {
                endpoints += docs.len();
                match write_group(&analysis, &root, labels, controller, desc, docs) {
                    Ok(relative) => {
                        written += 1;
                        last_target = config::project_path(&root, &relative);
                        log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
                    }
                    Err(error) => {
                        write_failed += 1;
                        log_line(&format!("✗ {controller}: {error}"));
                    }
                }
            }
        }

        let mut pushed = String::new();
        let mut push_failed = 0usize;
        let mut last_url = String::new();
        if target == "yapi" {
            if analysis.config.yapi_server.is_empty() {
                return Ok("未配置 YAPI 服务器地址：Settings › Plugins › API Export › 常规。".to_string());
            }
            let Some(token) = config::token() else {
                return Ok("还没有 YAPI Token：在面板底部填入后点「保存 Token」。".to_string());
            };
            let total = analysis.groups.len() as u32;
            let outcome = push_groups(&analysis, &token, &analysis.groups, &task, total)?;
            if !task.is_cancelled() {
                task.report(total, Some(total), None);
            }
            push_failed = outcome.failed;
            last_url = outcome.last_url.clone();
            pushed = if outcome.failed == 0 {
                format!("推送 {} 个接口", outcome.succeeded)
            } else {
                format!("推送 {} 个成功、{} 个失败", outcome.succeeded, outcome.failed)
            };
        } else if matches!(target, "openapi-json" | "openapi-yaml" | "postman") {
            let total = analysis.groups.len() as u32;
            for (position, group) in analysis.groups.iter().enumerate() {
                if task.is_cancelled() {
                    break;
                }
                let (controller, desc, docs) = group;
                endpoints += docs.len();
                let stem = markdown::file_stem(desc, controller);
                let (relative, content) = match target {
                    "openapi-yaml" => (
                        format!("{}/{}.yaml", analysis.config.openapi_dir, stem),
                        openapi::to_yaml(std::slice::from_ref(group), &analysis.config),
                    ),
                    "postman" => (
                        format!("{}/{}.postman_collection.json", analysis.config.postman_dir, stem),
                        postman::to_json_pretty(std::slice::from_ref(group), &analysis.config),
                    ),
                    _ => (
                        format!("{}/{}.json", analysis.config.openapi_dir, stem),
                        openapi::to_json_pretty(std::slice::from_ref(group), &analysis.config),
                    ),
                };
                let target_path = config::project_path(&root, &relative);
                match analysis.project.write_file(&target_path, &content) {
                    Ok(()) => {
                        written += 1;
                        last_target = target_path.clone();
                        log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
                    }
                    Err(error) => {
                        write_failed += 1;
                        log_line(&format!("✗ {controller}: {error}"));
                    }
                }
                task.report(position as u32 + 1, Some(total), Some(controller.as_str()));
            }
            if !task.is_cancelled() {
                task.report(total, Some(total), None);
            }
        } else if !task.is_cancelled() {
            let total = analysis.groups.len() as u32;
            task.report(total, Some(total), None);
        }

        if analysis.config.panel_open_after_export && !last_target.is_empty() {
            let _ = host::open_editor(&last_target, None);
        }

        let mut parts: Vec<String> = Vec::new();
        if written > 0 {
            parts.push(format!("已导出 {written} 个文件（{endpoints} 个接口）"));
        }
        if write_failed > 0 {
            parts.push(format!("{write_failed} 个文件写入失败"));
        }
        if !pushed.is_empty() {
            parts.push(pushed);
        }
        let message =
            if parts.is_empty() { "没有导出任何内容。".to_string() } else { format!("{}。", parts.join("；")) };
        let level = if write_failed > 0 || push_failed > 0 {
            NotificationLevel::Warning
        } else {
            NotificationLevel::Info
        };
        announce(level, &message, &last_url);
        Ok(message)
    }
}

impl views::Views for ApiExport {
    fn render(&mut self, _view: &str, _viewport: Option<Viewport>, _ctx: &Invocation) -> Result<View, Error> {
        if self.pending.is_empty() {
            return Ok(View::message("还没有接口。打开一个 Controller，按 Ctrl+Alt+E 载入。"));
        }
        Ok(View::new(Body::Html(picker_html(&self.pending))))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        // 页面只发 JSON 文本；认不出来就当没事发生，不要影响插件的其它命令。
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Ok(());
        };
        let action = value.get("action").and_then(Value::as_str).unwrap_or_default();

        let reply = match action {
            "token" => {
                let token = value.get("value").and_then(Value::as_str).unwrap_or_default().trim().to_string();
                if token.is_empty() {
                    "Token 为空，没有保存".to_string()
                } else {
                    match config::save_token(&token) {
                        Ok(()) => format!("Token 已保存（长度 {}）", token.chars().count()),
                        Err(error) => format!("保存失败：{error}"),
                    }
                }
            }
            "export" => {
                let target = value.get("target").and_then(Value::as_str).unwrap_or("yapi").to_string();
                let picked: Vec<usize> = value
                    .get("picked")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(|item| item.as_u64().map(|n| n as usize)).collect())
                    .unwrap_or_default();
                self.export_picked(ctx, &target, &picked).unwrap_or_else(|error| format!("导出失败：{error}"))
            }
            _ => "未知操作".to_string(),
        };

        // 回显给页面；发不出去也不影响导出本身。
        let reply_json = Value::String(reply).to_string();
        let _ = host::post_view_message(view, &format!("{{\"message\":{reply_json}}}"));
        Ok(())
    }
}

/// 面板页面的静态部分（样式 + 骨架）。
const PICKER_HEAD: &str = r#"<!doctype html><meta charset="utf-8">
<style>
html,body{margin:0;height:100%;background:transparent;color:var(--openidea-fg);
  font-family:var(--openidea-font-ui);font-size:var(--openidea-font-size)}
.wrap{display:flex;flex-direction:column;height:100vh;box-sizing:border-box;padding:8px;gap:8px}
input{box-sizing:border-box;padding:4px 8px;border:1px solid var(--openidea-border);
  border-radius:6px;background:var(--openidea-bg-input);color:var(--openidea-fg);font:inherit}
.list{flex:1;overflow:auto;border:1px solid var(--openidea-border);border-radius:6px}
.row{display:flex;align-items:center;gap:8px;padding:4px 8px}
.row:hover{background:var(--openidea-bg-hover)}
.row .n{font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.row .mp{margin-left:auto;color:var(--openidea-fg-muted);white-space:nowrap}
.bar{display:flex;gap:8px;flex-wrap:wrap}
button{padding:4px 10px;border:1px solid var(--openidea-border);border-radius:6px;
  background:var(--openidea-bg-elevated);color:var(--openidea-fg);font:inherit;cursor:pointer}
button:hover{background:var(--openidea-bg-hover)}
#status{color:var(--openidea-fg-muted);min-height:1.2em}
</style>
<div class="wrap">
  <div class="bar">
    <input id="q" type="text" placeholder="筛选：接口名 / 路径 / 方法" style="flex:1">
    <button id="all">全选</button>
  </div>
  <div class="list" id="list"></div>
  <div class="bar">
    <button data-target="markdown">导出 Markdown</button>
    <button data-target="yapi">推送到 YAPI</button>
  </div>
  <div class="bar">
    <button data-target="openapi-json">OpenAPI JSON</button>
    <button data-target="openapi-yaml">OpenAPI YAML</button>
    <button data-target="postman">Postman</button>
  </div>
  <div class="bar">
    <input id="token" type="password" placeholder="YAPI Token（未设置时填这里）" style="flex:1">
    <button id="save">保存 Token</button>
  </div>
  <div id="status"></div>
</div>
"#;

/// 面板页面的脚本部分。勾选状态放在 JS 里，筛选不会丢选择。
const PICKER_SCRIPT: &str = r#"
const listEl = document.getElementById('list');
const qEl = document.getElementById('q');
const allEl = document.getElementById('all');
const stEl = document.getElementById('status');
const chosen = new Set();
function visible() {
  const kw = qEl.value.trim().toLowerCase();
  return ITEMS.filter(it => !kw || (it.n + ' ' + it.m + ' ' + it.p).toLowerCase().includes(kw));
}
// 按钮文案只看当前筛选结果；手动勾选也要同步，避免“全选”实际执行全不选。
function syncAllLabel() {
  const shown = visible();
  allEl.textContent = shown.length && shown.every(it => chosen.has(it.i)) ? '全不选' : '全选';
}
function draw() {
  const shown = visible();
  listEl.innerHTML = '';
  shown.forEach(it => {
    const row = document.createElement('div');
    row.className = 'row';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = chosen.has(it.i);
    cb.addEventListener('change', () => {
      cb.checked ? chosen.add(it.i) : chosen.delete(it.i);
      syncAllLabel();
    });
    const n = document.createElement('span');
    n.className = 'n';
    n.textContent = it.n;
    const mp = document.createElement('span');
    mp.className = 'mp';
    mp.textContent = it.m + '  ' + it.p;
    row.append(cb, n, mp);
    listEl.appendChild(row);
  });
  syncAllLabel();
}
qEl.addEventListener('input', draw);
allEl.addEventListener('click', () => {
  const shown = visible();
  const all = shown.length && shown.every(it => chosen.has(it.i));
  shown.forEach(it => all ? chosen.delete(it.i) : chosen.add(it.i));
  draw();
});
document.querySelectorAll('button[data-target]').forEach(btn => {
  btn.addEventListener('click', () => {
    if (!chosen.size) { stEl.textContent = '先在列表里勾选接口'; return; }
    stEl.textContent = '导出中…';
    openidea.postMessage(JSON.stringify({ action: 'export', target: btn.dataset.target, picked: [...chosen] }));
  });
});
document.getElementById('save').addEventListener('click', () => {
  const v = document.getElementById('token').value.trim();
  if (!v) { stEl.textContent = 'Token 为空'; return; }
  openidea.postMessage(JSON.stringify({ action: 'token', value: v }));
});
openidea.onMessage(text => {
  try { stEl.textContent = JSON.parse(text).message || text; } catch (e) { stEl.textContent = text; }
});
draw();
"#;

/// 把待选接口渲染成一页 HTML（数据以 JSON 内嵌，页面自己筛选）。
fn picker_html(groups: &[Group]) -> String {
    let mut rows: Vec<Value> = Vec::new();
    let mut index = 0usize;
    for (controller, _desc, docs) in groups {
        for doc in docs {
            let name = if doc.name.trim().is_empty() {
                format!("{} {}", doc.method.as_str(), doc.path)
            } else {
                doc.name.trim().to_string()
            };
            rows.push(json!({
                "i": index,
                "n": name,
                "m": doc.method.as_str(),
                "p": doc.path,
                "c": controller,
            }));
            index += 1;
        }
    }
    // `</` 会把 <script> 提前闭合，必须转义。
    let data = Value::Array(rows).to_string().replace("</", "<\\/");
    format!("{PICKER_HEAD}<script>const ITEMS = {data};\n{PICKER_SCRIPT}</script>")
}

/// 按面板回传的扁平下标过滤分组，保持原顺序。
fn filter_groups(groups: &[Group], picked: &[usize]) -> Vec<Group> {
    let wanted: HashSet<usize> = picked.iter().copied().collect();
    let mut out: Vec<Group> = Vec::new();
    let mut index = 0usize;
    for (controller, desc, docs) in groups {
        let mut kept: Vec<ApiDoc> = Vec::new();
        for doc in docs {
            if wanted.contains(&index) {
                kept.push(doc.clone());
            }
            index += 1;
        }
        if !kept.is_empty() {
            out.push((controller.clone(), desc.clone(), kept));
        }
    }
    out
}

/// 只保留光标所在方法产生的 ApiDoc；右键方法级命令共用。
fn analyze_caret(ctx: &Invocation, config: Config, task: &Task) -> Result<Option<Analysis>, Error> {
    let Some(mut analysis) = analyze(ctx, Scope::Current, config, task)? else {
        return Ok(None);
    };
    let Some(editor) = ctx.editor() else {
        return Ok(None);
    };
    let file = editor.path();
    let line = editor
        .selections()?
        .first()
        .map(|range| range.start.line as usize + 1)
        .unwrap_or(0);
    analysis.groups = filter_groups_to_caret(analysis.groups, &file, line);
    Ok(Some(analysis))
}

fn filter_groups_to_caret(groups: Vec<Group>, file: &str, line: usize) -> Vec<Group> {
    let mut out = Vec::new();
    for (controller, desc, docs) in groups {
        let kept: Vec<ApiDoc> = docs
            .into_iter()
            .filter(|doc| {
                same_file(&doc.source_file, file)
                    && doc.source_line > 0
                    && doc.source_line <= line
                    && line <= doc.source_line_end
            })
            .collect();
        if kept.is_empty() {
            continue;
        }
        // 相邻方法的行区间会在边界重叠：下一个方法的 line_start 从前一个方法
        // 结束行算起。同一行命中多个方法时取结束行最早的，避免单行方法把下一个
        // 方法也带进来。
        let end = kept.iter().map(|doc| doc.source_line_end).min().unwrap_or(0);
        let kept: Vec<ApiDoc> = kept.into_iter().filter(|doc| doc.source_line_end == end).collect();
        out.push((controller, desc, kept));
    }
    out
}

#[derive(Clone, Copy)]
enum CopyKind {
    Path,
    Url,
    Curl,
}

fn copy_at_caret(ctx: &Invocation, kind: CopyKind) -> Result<Option<String>, Error> {
    let needs_server = matches!(kind, CopyKind::Url | CopyKind::Curl);
    let config = if needs_server { config_with_server(ctx) } else { Config::load() };
    if needs_server && http::server_url(&config).is_empty() {
        return report_failure(
            "未配置服务器地址：Settings › Plugins › API Export › 导出。填好后点 Apply 再试。",
        );
    }
    let task = host::begin_task("API Export: 复制接口", true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    if analysis.groups.is_empty() {
        return method_missing();
    }
    let text = copy_text(&analysis.groups, kind, &analysis.config);
    host::copy_to_clipboard(&text)?;
    let count = analysis.groups.iter().map(|(_, _, docs)| docs.len()).sum::<usize>();
    let label = match kind {
        CopyKind::Path => "接口路径",
        CopyKind::Url => "完整 URL",
        CopyKind::Curl => " cURL",
    };
    let message = format!("已复制 {count} 个接口的{label}。");
    host::notify(NotificationLevel::Info, "API Export", &message);
    Ok(Some(message))
}

fn copy_text(groups: &[(String, String, Vec<ApiDoc>)], kind: CopyKind, config: &Config) -> String {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for (_, _, docs) in groups {
        for doc in docs {
            let value = match kind {
                CopyKind::Path => doc.path.clone(),
                CopyKind::Url => http::full_url(config, &doc.path),
                CopyKind::Curl => http::curl(doc, config),
            };
            if seen.insert(value.clone()) {
                lines.push(value);
            }
        }
    }
    lines.join("\n")
}

fn method_missing() -> Result<Option<String>, Error> {
    let message = "请把光标放到接口方法上。".to_string();
    host::notify(NotificationLevel::Warning, "API Export", &message);
    Ok(Some(message))
}

fn export_current_markdown(ctx: &Invocation) -> Result<Option<String>, Error> {
    let config = Config::load();
    let task = host::begin_task("API Export: 导出当前接口", true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    if analysis.groups.is_empty() {
        return method_missing();
    }
    let root = analysis.project.root()?;
    let labels = labels::Labels::current();
    let mut written = 0usize;
    let mut endpoints = 0usize;
    let mut last_target = String::new();
    for (controller, desc, docs) in &analysis.groups {
        let relative = write_method_group(&analysis, &root, labels, controller, desc, docs)?;
        last_target = config::project_path(&root, &relative);
        written += 1;
        endpoints += docs.len();
        log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
    }
    let body = format!("已导出 {endpoints} 个接口到 {written} 个文件。");
    announce_file(NotificationLevel::Info, &body, &last_target);
    if analysis.config.open_after_export {
        let _ = host::open_editor(&last_target, None);
    }
    Ok(Some(body))
}

/// 方法级导出的文件名：Controller 与接口各取一段，和 Markdown/.http 保持一致。
fn method_stems(desc: &str, controller: &str, docs: &[ApiDoc]) -> (String, String) {
    let controller_stem = markdown::file_stem(desc, controller);
    let method_label = docs
        .first()
        .map(|doc| {
            if doc.name.trim().is_empty() {
                format!("{}_{}", doc.method.as_str(), doc.path)
            } else {
                doc.name.trim().to_string()
            }
        })
        .unwrap_or_else(|| "method".to_string());
    (controller_stem, markdown::file_stem(&method_label, controller))
}

fn write_method_group(
    analysis: &Analysis,
    root: &str,
    labels: &labels::Labels,
    controller: &str,
    desc: &str,
    docs: &[ApiDoc],
) -> Result<String, Error> {
    let (controller_stem, method_stem) = method_stems(desc, controller, docs);
    let relative = format!(
        "{}/{}-{}.md",
        analysis.config.markdown_dir, controller_stem, method_stem
    );
    let target = config::project_path(root, &relative);
    let content = markdown::render_file(controller, docs, labels);
    analysis.project.write_file(&target, &content)?;
    Ok(relative)
}

fn generate_http(ctx: &Invocation) -> Result<Option<String>, Error> {
    let config = config_with_server(ctx);
    if http::server_url(&config).is_empty() {
        return report_failure(
            "未配置服务器地址：Settings › Plugins › API Export › 导出。填好后点 Apply 再试。",
        );
    }
    let task = host::begin_task("API Export: 生成 .http", true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    let Some((controller, desc, docs)) = analysis.groups.first() else {
        return method_missing();
    };
    let root = analysis.project.root()?;
    let (controller_stem, method_stem) = method_stems(desc, controller, docs);
    let relative = format!("{}/{}-{}.http", analysis.config.http_dir, controller_stem, method_stem);
    let target = config::project_path(&root, &relative);
    let content = http::http_file(docs, &analysis.config);
    analysis.project.write_file(&target, &content).map_err(|error| {
        Error::Failed(format!("无法写入 {target}（文件可能已打开且有未保存修改）：{error}"))
    })?;
    let body = format!("已生成 .http 文件：{relative}");
    announce_file(NotificationLevel::Info, &body, &target);
    let _ = host::open_editor(&target, None);
    Ok(Some(body))
}

fn export_current_yapi(ctx: &Invocation) -> Result<Option<String>, Error> {
    let config = Config::load();
    if config.yapi_server.is_empty() {
        return report_failure(
            "未配置 YAPI 服务器地址：Settings › Plugins › API Export › 常规。填好后点 Apply 再试。",
        );
    }
    let task = host::begin_task("API Export: 推送当前接口", true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    if analysis.groups.is_empty() {
        return method_missing();
    }
    let Some(token) = ensure_token()? else {
        return Ok(None);
    };
    let total = analysis.groups.len() as u32;
    let outcome = push_groups(&analysis, &token, &analysis.groups, &task, total)?;
    finish_push(total, outcome, &task)
}

#[derive(Clone, Copy)]
enum CurrentFileKind {
    OpenApiJson,
    OpenApiYaml,
    Postman,
}

/// 导出光标所在方法为单个 OpenAPI / Postman 文件。
fn export_current_file(ctx: &Invocation, kind: CurrentFileKind) -> Result<Option<String>, Error> {
    let config = config_with_server(ctx);
    let task_title = match kind {
        CurrentFileKind::OpenApiJson | CurrentFileKind::OpenApiYaml => "API Export: 导出当前接口 OpenAPI",
        CurrentFileKind::Postman => "API Export: 导出当前接口 Postman",
    };
    let task = host::begin_task(task_title, true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    if analysis.groups.is_empty() {
        return method_missing();
    }
    let root = analysis.project.root()?;
    let mut written = 0usize;
    let mut endpoints = 0usize;
    let mut last_target = String::new();
    for group in &analysis.groups {
        let (controller, desc, docs) = group;
        let (controller_stem, method_stem) = method_stems(desc, controller, docs);
        let (relative, content) = match kind {
            CurrentFileKind::OpenApiJson => (
                format!("{}/{}-{}.json", analysis.config.openapi_dir, controller_stem, method_stem),
                openapi::to_json_pretty(std::slice::from_ref(group), &analysis.config),
            ),
            CurrentFileKind::OpenApiYaml => (
                format!("{}/{}-{}.yaml", analysis.config.openapi_dir, controller_stem, method_stem),
                openapi::to_yaml(std::slice::from_ref(group), &analysis.config),
            ),
            CurrentFileKind::Postman => (
                format!(
                    "{}/{}-{}.postman_collection.json",
                    analysis.config.postman_dir, controller_stem, method_stem
                ),
                postman::to_json_pretty(std::slice::from_ref(group), &analysis.config),
            ),
        };
        let target = config::project_path(&root, &relative);
        analysis.project.write_file(&target, &content).map_err(|error| {
            Error::Failed(format!("无法写入 {target}（文件可能已打开且有未保存修改）：{error}"))
        })?;
        last_target = target;
        written += 1;
        endpoints += docs.len();
        log_line(&format!("✓ {relative}（{} 个接口）", docs.len()));
    }
    let body = format!("已导出 {endpoints} 个接口到 {written} 个文件。");
    announce_file(NotificationLevel::Info, &body, &last_target);
    if analysis.config.open_after_export {
        let _ = host::open_editor(&last_target, None);
    }
    Ok(Some(body))
}

#[derive(Clone, Copy)]
enum CurrentCopyKind {
    OpenApiJson,
    OpenApiYaml,
    Postman,
}

/// 复制光标所在方法的 OpenAPI / Postman 定义到剪贴板。
fn copy_current_definition(ctx: &Invocation, kind: CurrentCopyKind) -> Result<Option<String>, Error> {
    let config = config_with_server(ctx);
    let task = host::begin_task("API Export: 复制接口定义", true);
    let Some(analysis) = analyze_caret(ctx, config, &task)? else {
        return method_missing();
    };
    if analysis.groups.is_empty() {
        return method_missing();
    }
    let text = match kind {
        CurrentCopyKind::OpenApiJson => openapi::to_json_pretty(&analysis.groups, &analysis.config),
        CurrentCopyKind::OpenApiYaml => openapi::to_yaml(&analysis.groups, &analysis.config),
        CurrentCopyKind::Postman => postman::to_json_pretty(&analysis.groups, &analysis.config),
    };
    host::copy_to_clipboard(&text)?;
    let message = match kind {
        CurrentCopyKind::OpenApiJson => "已复制当前接口的 OpenAPI JSON。",
        CurrentCopyKind::OpenApiYaml => "已复制当前接口的 OpenAPI YAML。",
        CurrentCopyKind::Postman => "已复制当前接口的 Postman Collection。",
    };
    host::notify(NotificationLevel::Info, "API Export", message);
    Ok(Some(message.to_string()))
}

fn push_yapi(ctx: &Invocation, scope: Scope) -> Result<Option<String>, Error> {
    // 配置校验放在索引之前：缺 server 时不该先花几十秒解析整个项目。
    let config = Config::load();
    if config.yapi_server.is_empty() {
        return report_failure(
            "未配置 YAPI 服务器地址：Settings › Plugins › API Export › 常规。填好后点 Apply 再试。",
        );
    }

    let task = host::begin_task("API Export: 推送 YAPI", true);
    let Some(analysis) = analyze(ctx, scope, config, &task)? else {
        return Ok(Some("未找到可导出的接口。".to_string()));
    };

    let Some(token) = ensure_token()? else {
        return Ok(None);
    };

    let total = analysis.groups.len() as u32;
    let outcome = push_groups(&analysis, &token, &analysis.groups, &task, total)?;
    finish_push(total, outcome, &task)
}

/// 一次推送的结果。
struct PushOutcome {
    succeeded: usize,
    failed: usize,
    last_url: String,
}

/// 把若干组接口推到 YAPI。`全部推送` 与 `选择导出` 共用这一段。
fn push_groups(
    analysis: &Analysis,
    token: &str,
    groups: &[(String, String, Vec<ApiDoc>)],
    task: &Task,
    total: u32,
) -> Result<PushOutcome, Error> {
    let transport = HostTransport;
    let client = yapi::Client::new(
        analysis.config.yapi_server.as_str(),
        token,
        analysis.config.switch_notice,
        &transport,
    );
    let mut project_info = client.project().map_err(to_plugin_error)?;

    let now = now_seconds();
    let mut outcome = PushOutcome { succeeded: 0, failed: 0, last_url: String::new() };

    for (position, (controller, desc, docs)) in groups.iter().enumerate() {
        if task.is_cancelled() {
            break;
        }
        task.report(position as u32, Some(total), Some(controller.as_str()));

        let catid = match client.ensure_cat(&mut project_info, controller, desc) {
            Ok(catid) => catid,
            Err(error) => {
                outcome.failed += docs.len();
                log_line(&format!("✗ {controller} 分类：{error}"));
                continue;
            }
        };

        for doc in docs {
            match client.save(&catid, doc, now) {
                Ok(id) => {
                    outcome.succeeded += 1;
                    log_line(&format!("✓ {} {} → {}", doc.method.as_str(), doc.path, doc.name));
                    if !id.is_empty() && !project_info.id.is_empty() {
                        outcome.last_url =
                            format!("{}/project/{}/interface/api/{}", client.server, project_info.id, id);
                    }
                }
                Err(error) => {
                    outcome.failed += 1;
                    log_line(&format!("✗ {} {}：{error}", doc.method.as_str(), doc.path));
                }
            }
        }
    }
    Ok(outcome)
}

fn finish_push(total: u32, outcome: PushOutcome, task: &Task) -> Result<Option<String>, Error> {
    // 同 export_markdown_all：补一次满格，否则进度条永远差最后一格。
    if !task.is_cancelled() {
        task.report(total, Some(total), None);
    }

    let body = if outcome.failed == 0 {
        if outcome.last_url.is_empty() {
            format!("已推送 {} 个接口。", outcome.succeeded)
        } else {
            format!("已推送 {} 个接口：{}", outcome.succeeded, outcome.last_url)
        }
    } else {
        format!("{} 个成功，{} 个失败；详情见 Output › API Export。", outcome.succeeded, outcome.failed)
    };
    let level = if outcome.failed == 0 { NotificationLevel::Info } else { NotificationLevel::Warning };
    announce(level, &body, &outcome.last_url);
    Ok(Some(body))
}

/// 取 YAPI Token；没设置就当场问一句并保存，用户取消返回 `None`。
fn ensure_token() -> Result<Option<String>, Error> {
    if let Some(token) = config::token() {
        return Ok(Some(token));
    }
    log_line("没有 Token，打开输入框");
    let value = match host::input("还没有设置 YAPI Token，请粘贴项目 Token（回车保存）", None) {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(None),
        Err(error) => return interactive_failure(error, "打开 Token 输入框"),
    };
    let value = value.trim().to_string();
    if value.is_empty() {
        return Ok(None);
    }
    config::save_token(&value)?;
    Ok(Some(value))
}

fn set_token() -> Result<Option<String>, Error> {
    log_line("打开 Token 输入框");
    let value = match host::input("YAPI 项目 Token", None) {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(None),
        Err(error) => return interactive_failure(error, "打开 Token 输入框"),
    };
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(invalid("Token 不能为空。"));
    }
    config::save_token(&value)?;
    let body = format!("已保存 YAPI Token（长度 {}）。", value.chars().count());
    host::notify(NotificationLevel::Info, "API Export", &body);
    Ok(Some(body))
}

// ============================ 上下文与索引 ============================

fn analyze(ctx: &Invocation, scope: Scope, config: Config, task: &Task) -> Result<Option<Analysis>, Error> {
    let project = ctx.project().ok_or_else(|| invalid("请先打开一个项目。"))?;

    let current_path = if scope == Scope::Current { Some(current_java_file(ctx)?) } else { None };

    let read_started = Instant::now();
    let scan = java_files(&project, task, current_path.as_deref())?;
    let read_time = read_started.elapsed();

    // 闭包模式（当前 Controller）不报"项目太大被截断"，因为那本来就不是全量扫描。
    let note = if scan.truncated && current_path.is_none() {
        format!("（项目共 {} 个 .java，超出索引预算，已截断）", scan.total)
    } else {
        String::new()
    };
    // 分两行打日志：万一还是在解析阶段被 kill，至少能看到读取了多少、多大。
    log_line(&format!(
        "读取 {} 个文件 / {:.1} MB，用时 {read_time:?}{note}",
        scan.sources.len(),
        scan.bytes as f64 / (1024.0 * 1024.0),
    ));

    let parse_started = Instant::now();
    let index = TypeIndex::build_from_sources(&scan.sources);
    log_line(&format!("解析完成，用时 {:?}", parse_started.elapsed()));
    if scan.truncated && current_path.is_none() {
        host::notify(
            NotificationLevel::Warning,
            "API Export",
            &format!(
                "项目含 {} 个 .java，超出索引预算，只分析了 {} 个；未覆盖的类型会退化成 object。",
                scan.total,
                scan.sources.len()
            ),
        );
    }

    let (type_shapes, warnings) = type_shape::TypeShapes::parse(&config.type_shapes);
    for warning in warnings {
        log_line(&format!("typeShapes：{warning}"));
    }
    let options = spring::SpringOptions {
        controller_annotations: config.controller_annotations.clone(),
        max_depth: config.max_depth,
        type_shapes,
    };
    let spring = spring::Spring::new(&index, &options);

    let mut groups: Vec<(String, String, Vec<ApiDoc>)> = Vec::new();
    let mut parse_warnings = 0usize;

    match current_path {
        Some(path) => {
            let classes: Vec<&ClassInfo> =
                index.classes().iter().filter(|class| same_file(&class.file, &path)).collect();
            if classes.is_empty() {
                log_line(&format!(
                    "当前文件没有匹配到任何已解析的类：{path}（索引里共 {} 个类）",
                    index.len()
                ));
                return Ok(None);
            }
            for class in classes {
                if !spring.is_controller(class) {
                    continue;
                }
                let (docs, warnings) = spring.collect_with_warnings(class);
                parse_warnings += warnings.len();
                for warning in warnings {
                    log_line(&format!("解析警告（{}）：{warning}", class.simple));
                }
                if docs.is_empty() {
                    continue;
                }
                let desc = docs[0].controller_desc.clone();
                groups.push((class.simple.clone(), desc, docs));
            }
        }
        None => {
            // 展开字段树是本插件的 CPU 大头之一；每个 Controller 报一次进度，
            // 既让进度条动起来，也在长项目上给本次调用续 CPU 预算。
            let controllers = spring.controllers();
            let total = controllers.len().max(1) as u32;
            for (position, class) in controllers.into_iter().enumerate() {
                if position % 16 == 0 {
                    task.report(position as u32, Some(total), Some(class.simple.as_str()));
                }
                let (docs, warnings) = spring.collect_with_warnings(class);
                parse_warnings += warnings.len();
                for warning in warnings {
                    log_line(&format!("解析警告（{}）：{warning}", class.simple));
                }
                if docs.is_empty() {
                    continue;
                }
                let desc = docs[0].controller_desc.clone();
                groups.push((class.simple.clone(), desc, docs));
            }
        }
    }

    if parse_warnings > 0 {
        host::notify(
            NotificationLevel::Warning,
            "API Export",
            &format!("有 {parse_warnings} 条解析警告，详情见 Output。"),
        );
    }
    if groups.is_empty() {
        return Ok(None);
    }
    Ok(Some(Analysis { project, config, groups }))
}

fn current_java_file(ctx: &Invocation) -> Result<String, Error> {
    let editor = ctx.editor().ok_or_else(|| invalid("请先打开一个 Controller 文件。"))?;
    let path = editor.path();
    if !path.ends_with(".java") {
        return Err(invalid("当前文件不是 Java 源文件，请先打开一个 Controller。"));
    }
    Ok(path)
}

fn java_files(project: &Project, task: &Task, entry: Option<&str>) -> Result<Scan, Error> {
    let paths = project.find_files("**/*.java", MAX_FILES)?;
    let total = paths.len();

    if let Some(entry) = entry {
        return read_closure(project, task, &paths, entry);
    }

    let total_u32 = total.max(1) as u32;
    let mut scan = Scan { sources: Vec::with_capacity(total.min(4096)), total, bytes: 0, truncated: false };

    for (position, path) in paths.into_iter().enumerate() {
        if task.is_cancelled() {
            scan.truncated = true;
            break;
        }
        // 每读一小批就报一次进度：这既驱动进度条，也给本次调用续上 CPU 预算。
        if position % 32 == 0 {
            task.report(position as u32, Some(total_u32), Some(path.as_str()));
        }
        if !path.ends_with(".java") {
            continue;
        }
        if scan.bytes >= INDEX_BUDGET_BYTES {
            scan.truncated = true;
            break;
        }
        let Ok(text) = project.read_file(&path) else { continue };
        if text.len() > MAX_FILE_BYTES {
            continue;
        }
        scan.bytes += text.len();
        scan.sources.push((path, text));
    }
    Ok(scan)
}

/// 只读「当前 Controller + 它在签名/字段里真正引用到的类」这一个闭包。
///
/// 按**类型名**展开，而不是按 import 展开：一条 `import com.x.dto.*;` 会把整个包
/// （几百个文件）牵进来，很快就顶到上限、把真正需要的 DTO 挤掉——那正是导出里
/// 响应体变成 `{}` 的原因。
fn read_closure(project: &Project, task: &Task, paths: &[String], entry: &str) -> Result<Scan, Error> {
    let normalized: Vec<String> = paths.iter().map(|path| normalize_path_text(path)).collect();
    let total = normalized.len();
    let mut scan = Scan { sources: Vec::new(), total, bytes: 0, truncated: false };

    let Some(start) = normalized.iter().position(|path| same_file(path, entry)) else {
        log_line(&format!("索引里找不到当前文件：{entry}"));
        return Ok(scan);
    };

    // 文件名 → 下标。同名类可能在多个包，全部保留，最终交给 TypeIndex 的解析顺序挑。
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, path) in normalized.iter().enumerate() {
        if let Some(name) = path.rsplit('/').next() {
            by_name.entry(name.to_string()).or_default().push(index);
        }
    }

    let mut seen: HashSet<usize> = HashSet::new();
    let mut pending: Vec<usize> = Vec::new();
    if seen.insert(start) {
        pending.push(start);
    }

    let mut cursor = 0usize;
    while cursor < pending.len() {
        if task.is_cancelled() || scan.bytes >= INDEX_BUDGET_BYTES || scan.sources.len() >= CLOSURE_MAX_FILES {
            scan.truncated = true;
            break;
        }
        let index = pending[cursor];
        cursor += 1;
        let Ok(text) = project.read_file(&normalized[index]) else { continue };
        if text.len() > MAX_FILE_BYTES {
            continue;
        }
        scan.bytes += text.len();

        for name in type_names(&parse_unit(&normalized[index], &text)) {
            if let Some(indexes) = by_name.get(&format!("{name}.java")) {
                for candidate in indexes {
                    if seen.insert(*candidate) {
                        pending.push(*candidate);
                    }
                }
            }
        }
        scan.sources.push((normalized[index].clone(), text));

        if cursor % 16 == 0 {
            task.report(scan.sources.len() as u32, None, Some(normalized[index].as_str()));
        }
    }

    log_line(&format!(
        "闭包索引：入口 {start}，待读 {} 个，实际读取 {} 个{}",
        pending.len(),
        scan.sources.len(),
        if scan.truncated { "（已截断）" } else { "" }
    ));
    Ok(scan)
}

/// 一个编译单元里被引用到的类型简单名（含泛型实参、父类、接口、字段、方法签名、注解常量）。
fn type_names(unit: &Unit) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for class in &unit.classes {
        for annotation in &class.annotations {
            collect_annotation_names(annotation, &unit.imports, &mut out);
        }
        for ty in class.extends.iter().chain(class.implements.iter()) {
            collect_type_names(ty, &mut out);
        }
        for field in &class.fields {
            collect_type_names(&field.ty, &mut out);
            for annotation in &field.annotations {
                collect_annotation_names(annotation, &unit.imports, &mut out);
            }
        }
        for method in &class.methods {
            for annotation in &method.annotations {
                collect_annotation_names(annotation, &unit.imports, &mut out);
            }
            if let Some(ret) = &method.ret {
                collect_type_names(ret, &mut out);
            }
            for param in &method.params {
                collect_type_names(&param.ty, &mut out);
                for annotation in &param.annotations {
                    collect_annotation_names(annotation, &unit.imports, &mut out);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 注解里可能引用跨文件常量（例如 @GetMapping(ApiPaths.USERS)）；闭包要按名字把 owner 文件读进来。
fn collect_annotation_names(annotation: &Annotation, imports: &[String], out: &mut Vec<String>) {
    collect_expr_names(&annotation.name, imports, out);
    for (_, value) in &annotation.args {
        collect_arg_value_names(value, imports, out);
    }
}

fn collect_arg_value_names(value: &ArgValue, imports: &[String], out: &mut Vec<String>) {
    match value {
        ArgValue::Array(items) => {
            for item in items {
                collect_arg_value_names(item, imports, out);
            }
        }
        ArgValue::Raw(raw) | ArgValue::Enum(raw) => collect_expr_names(raw, imports, out),
        ArgValue::Str(_) | ArgValue::Bool(_) | ArgValue::Int(_) => {}
    }
}

fn collect_expr_names(expr: &str, imports: &[String], out: &mut Vec<String>) {
    let ids = identifiers(expr);
    for id in &ids {
        if id.chars().next().is_some_and(|ch| ch.is_uppercase()) {
            out.push((*id).to_string());
        }
    }
    // 静态 import 的裸常量名：USERS -> import com.acme.ApiPaths.USERS -> 读 ApiPaths.java
    if ids.len() == 1 {
        let name = ids[0];
        if let Some(owner) = imports.iter().find_map(|import| import.strip_suffix(&format!(".{name}"))) {
            if let Some(simple) = owner.rsplit('.').next() {
                if !simple.is_empty() {
                    out.push(simple.to_string());
                }
            }
        } else if let Some(owner) = imports.iter().find_map(|import| import.strip_suffix(".*")) {
            // static wildcard import: com.acme.ApiPaths.*；只收大写类名，避免把包名当文件。
            if let Some(simple) = owner.rsplit('.').next() {
                if simple.chars().next().is_some_and(|ch| ch.is_uppercase()) {
                    out.push(simple.to_string());
                }
            }
        }
    }
}

fn identifiers(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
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
        let is_ident = ch.is_alphanumeric() || ch == '_' || ch == '$';
        if is_ident {
            if start.is_none() {
                start = Some(offset);
            }
        } else {
            if let Some(begin) = start.take() {
                out.push(&expr[begin..offset]);
            }
            match ch {
                '"' => in_string = true,
                '\'' => in_char = true,
                _ => {}
            }
        }
    }
    if let Some(begin) = start {
        out.push(&expr[begin..]);
    }
    out
}

fn collect_type_names(ty: &TypeRef, out: &mut Vec<String>) {
    let simple = ty.simple_name();
    if !simple.is_empty() && !is_builtin_name(simple) {
        out.push(simple.to_string());
        // `Outer.Inner` 这种嵌套类：闭包按「简单名.java」找文件，外层类文件也要读。
        if let Some(outer) = ty.name.split('.').find(|part| part.chars().next().is_some_and(|c| c.is_uppercase())) {
            if outer != simple {
                out.push(outer.to_string());
            }
        }
    }
    for arg in &ty.args {
        if let Some(inner) = arg.as_type() {
            collect_type_names(inner, out);
        }
    }
}

/// 基本类型与常见 JDK 类型，没必要去项目里找。
fn is_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "void"
            | "boolean"
            | "byte"
            | "short"
            | "int"
            | "long"
            | "char"
            | "float"
            | "double"
            | "String"
            | "Object"
            | "Integer"
            | "Long"
            | "Short"
            | "Byte"
            | "Character"
            | "Float"
            | "Double"
            | "Boolean"
            | "List"
            | "Set"
            | "Map"
            | "Collection"
            | "Iterable"
            | "Optional"
    )
}

/// 两个路径是否指向同一个文件：容忍绝对/相对、分隔符差异。
fn same_file(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (a, b) = (normalize_path_text(a), normalize_path_text(b));
    a == b || a.ends_with(&b) || b.ends_with(&a)
}

// ============================ 与 SDK 的适配 ============================

/// 用 `host::fetch` 实现的 Transport。
struct HostTransport;

impl yapi::Transport for HostTransport {
    fn send(&self, request: &yapi::Request) -> Result<yapi::Response, yapi::YapiError> {
        let mut http = if request.method == "POST" {
            HttpRequest::post(&request.url, request.body.clone().unwrap_or_default())
        } else {
            HttpRequest::get(&request.url)
        };
        for (name, value) in &request.headers {
            http = http.header(name.as_str(), value.as_str());
        }
        http.timeout_ms = Some(15_000);

        match host::fetch(&http) {
            Ok(response) => Ok(yapi::Response { status: response.status, body: response.text() }),
            Err(Error::Denied(capability)) => Err(yapi::YapiError::Denied(capability)),
            Err(error) => Err(yapi::YapiError::Net(error.to_string())),
        }
    }
}

fn to_plugin_error(error: yapi::YapiError) -> Error {
    match error {
        yapi::YapiError::Denied(capability) => Error::Denied(capability),
        other => Error::Failed(other.to_string()),
    }
}

/// 发通知；有 YAPI 链接时额外挂一个「打开接口」按钮。
///
/// 通知正文是纯文本，URL 点不了；能点的是 `NotificationAction`——它只能触发本插件
/// 已声明的命令，所以再引出一个 `open-url` 命令，把 URL 当参数传过去开浏览器。
fn announce(level: NotificationLevel, body: &str, url: &str) {
    if url.is_empty() {
        host::notify(level, "API Export", body);
        return;
    }
    let action = NotificationAction::new("打开接口", "open-url").argument(url);
    if host::notify_with_actions(level, "API Export", body, &[action]).is_err() {
        // 按钮发不出去（命令没声明等）也不能吞掉结果，退回纯文本。
        host::notify(level, "API Export", body);
    }
}

/// `open-url` 命令：通知里的「打开接口」按钮把 URL 作为参数传进来。
fn open_link(arg: Option<&str>) -> Result<Option<String>, Error> {
    let Some(url) = arg.map(str::trim).filter(|url| url.starts_with("http://") || url.starts_with("https://"))
    else {
        return Ok(None);
    };
    host::open_url(url)?;
    Ok(None)
}

/// `open-file` 命令：通知里的「打开文件」按钮把路径作为参数传进来。
fn open_file(arg: Option<&str>) -> Result<Option<String>, Error> {
    let Some(path) = arg.map(str::trim).filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    host::open_editor(path, None)?;
    Ok(None)
}

/// 发通知；有刚写好的本地文件时挂一个「打开文件」按钮。
fn announce_file(level: NotificationLevel, body: &str, path: &str) {
    if path.is_empty() {
        host::notify(level, "API Export", body);
        return;
    }
    let action = NotificationAction::new("打开文件", "open-file").argument(path);
    if host::notify_with_actions(level, "API Export", body, &[action]).is_err() {
        host::notify(level, "API Export", body);
    }
}

fn invalid(message: &str) -> Error {
    Error::Invalid(message.to_string())
}

/// 失败时既写 Output 又弹一次错误提示。
/// IDE 对命令返回 `Err` 的呈现不够显眼，用户很容易以为"点了没反应"——
/// 尤其是配置类的失败（比如换了插件 id 之后 server 配置读不到了）。
fn report_failure(message: &str) -> Result<Option<String>, Error> {
    log_line(&format!("✗ {message}"));
    host::notify(NotificationLevel::Error, "API Export", message);
    Ok(None)
}

/// 交互式调用（选择框 / 输入框）失败时的收尾。
///
/// 最常见的一种失败是插件实例卡在"上一次没关闭的提问"上，之后**所有**交互调用都会被拒
/// （连设置页的 Token 按钮也弹不出来）。只有 Reload 能解，所以直接把做法写进提示里。
fn interactive_failure(error: Error, action: &str) -> Result<Option<String>, Error> {
    let text = error.to_string();
    let hint = if text.contains("waiting for your answer") {
        "插件实例卡在上一次没关掉的弹窗上了。打开 Settings › Plugins › API Export，点 Reload（或关掉再启用），然后再试。"
    } else {
        "请重试；如果一直失败，在 Settings › Plugins 里 Reload 一次插件。"
    };
    report_failure(&format!("{action}失败：{hint}"))
}

fn log_line(message: &str) {
    let _ = host::output_append(config::OUTPUT_CHANNEL, &format!("{message}\n"));
    // 同时写 IDE 日志：Output 面板用户不一定在看，但日志文件能直接读。
    host::log(LogLevel::Info, message);
}

fn normalize_path_text(path: &str) -> String {
    path.replace('\\', "/")
}

fn now_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_comparison_ignores_separators() {
        assert_eq!(normalize_path_text("D:\\proj\\a\\B.java"), "D:/proj/a/B.java");
        assert_eq!(normalize_path_text("/proj/a/B.java"), "/proj/a/B.java");
    }

    #[test]
    fn now_seconds_is_positive() {
        assert!(now_seconds() > 1_600_000_000);
    }

    fn doc(path: &str) -> ApiDoc {
        ApiDoc { path: path.to_string(), ..ApiDoc::default() }
    }

    #[test]
    fn filter_groups_keeps_only_the_selected_endpoints() {
        let groups = vec![
            ("A".to_string(), "a".to_string(), vec![doc("/a1"), doc("/a2")]),
            ("B".to_string(), "b".to_string(), vec![doc("/b1")]),
        ];
        // 扁平下标：/a1=0、/a2=1、/b1=2
        let picked = filter_groups(&groups, &[1, 2]);
        assert_eq!(picked.len(), 2, "两组都有选中项，都要保留");
        assert_eq!(picked[0].0, "A");
        assert_eq!(picked[0].2.len(), 1);
        assert_eq!(picked[0].2[0].path, "/a2");
        assert_eq!(picked[1].2[0].path, "/b1");
    }

    #[test]
    fn copies_unique_paths_and_urls() {
        let groups = vec![(
            "Ctl".to_string(),
            String::new(),
            vec![
                ApiDoc { path: "/a".to_string(), ..ApiDoc::default() },
                ApiDoc { path: "/a".to_string(), ..ApiDoc::default() },
                ApiDoc { path: "/b".to_string(), ..ApiDoc::default() },
            ],
        )];
        let config = Config {
            server_base_url: "http://localhost:8080".to_string(),
            context_path: "/api".to_string(),
            ..Config::default()
        };
        assert_eq!(copy_text(&groups, CopyKind::Path, &config), "/a\n/b");
        assert_eq!(
            copy_text(&groups, CopyKind::Url, &config),
            "http://localhost:8080/api/a\nhttp://localhost:8080/api/b"
        );
    }

    #[test]
    fn filters_groups_to_the_method_at_the_caret() {
        let groups = vec![(
            "Ctl".to_string(),
            String::new(),
            vec![
                ApiDoc {
                    source_file: "D:/p/Ctl.java".to_string(),
                    source_line: 5,
                    source_line_end: 9,
                    ..ApiDoc::default()
                },
                ApiDoc {
                    source_file: "D:/p/Ctl.java".to_string(),
                    source_line: 11,
                    source_line_end: 15,
                    ..ApiDoc::default()
                },
            ],
        )];
        let kept = filter_groups_to_caret(groups.clone(), "D:/p/Ctl.java", 7);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].2.len(), 1);
        assert_eq!(kept[0].2[0].source_line, 5);
        assert!(filter_groups_to_caret(groups, "D:/p/Ctl.java", 20).is_empty());
    }

    #[test]
    fn overlapping_method_ranges_pick_the_earlier_method() {
        let groups = vec![(
            "Ctl".to_string(),
            String::new(),
            vec![
                ApiDoc {
                    source_file: "D:/p/Ctl.java".to_string(),
                    source_line: 11,
                    source_line_end: 13,
                    ..ApiDoc::default()
                },
                ApiDoc {
                    source_file: "D:/p/Ctl.java".to_string(),
                    source_line: 13,
                    source_line_end: 16,
                    ..ApiDoc::default()
                },
            ],
        )];
        let kept = filter_groups_to_caret(groups, "D:/p/Ctl.java", 13);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].2.len(), 1);
        assert_eq!(kept[0].2[0].source_line, 11);
    }

    #[test]
    fn filter_groups_drops_groups_without_a_selection() {
        let groups = vec![
            ("A".to_string(), "a".to_string(), vec![doc("/a1")]),
            ("B".to_string(), "b".to_string(), vec![doc("/b1")]),
        ];
        // 扁平下标：/a1=0、/b1=1
        let picked = filter_groups(&groups, &[1]);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].0, "B");
    }

    #[test]
    fn picker_html_embeds_the_endpoints_and_escapes_script_end_tags() {
        let groups = vec![(
            "Ctl".to_string(),
            "desc".to_string(),
            vec![
                ApiDoc { name: "列表".to_string(), path: "/a</script>".to_string(), ..ApiDoc::default() },
                ApiDoc { name: String::new(), path: "/b".to_string(), ..ApiDoc::default() },
            ],
        )];
        let html = picker_html(&groups);
        assert!(html.contains("\"n\":\"列表\""), "接口名要进页面数据");
        assert!(!html.contains("/a</script>"), "数据里的 </script> 必须转义");
        assert!(html.contains("/a<\\/script>"));
        assert!(html.contains("\"m\":\"POST\""), "空名字时用方法+路径兜底");
    }

    #[test]
    fn picker_html_lists_the_export_targets() {
        let groups = vec![("Ctl".to_string(), String::new(), vec![ApiDoc::default()])];
        let html = picker_html(&groups);
        for target in ["markdown", "yapi", "openapi-json", "openapi-yaml", "postman"] {
            assert!(html.contains(&format!("data-target=\"{target}\"")), "缺少 {target} 按钮");
        }
        assert!(!html.contains("data-target=\"both\""), "两者都要按钮应已移除");
    }

    #[test]
    fn collect_type_names_includes_the_outer_class() {
        let ty = TypeRef { name: "com.acme.Outer.Inner".into(), args: Vec::new(), dims: 0 };
        let mut out = Vec::new();
        collect_type_names(&ty, &mut out);
        assert!(out.contains(&"Inner".to_string()));
        assert!(out.contains(&"Outer".to_string()));
    }

    #[test]
    fn closure_type_names_include_annotation_constant_owner() {
        let unit = parse_unit(
            "/p/com/acme/Ctl.java",
            r#"
package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping(ApiPaths.USERS)
public class Ctl {
    @GetMapping(BASE)
    public String get() { return ""; }
}
"#,
        );
        let names = type_names(&unit);
        assert!(names.contains(&"ApiPaths".to_string()), "{names:?}");
        assert!(names.contains(&"BASE".to_string()), "{names:?}");
    }

    #[test]
    fn closure_type_names_include_composed_annotation_owner() {
        let unit = parse_unit(
            "/p/com/acme/Ctl.java",
            r#"
package com.acme;

import org.springframework.web.bind.annotation.*;

@RestController
public class Ctl {
    @MyGet("/x")
    public String x() { return ""; }
}
"#,
        );
        let names = type_names(&unit);
        assert!(names.contains(&"MyGet".to_string()), "{names:?}");
    }

    #[test]
    fn export_summary_mentions_failures() {
        assert_eq!(export_summary(3, 0, 3, 10), "共 3 个 Controller、10 个接口，写入 3 个文件。");
        assert_eq!(export_summary(2, 1, 3, 10), "2 个成功，1 个失败；详情见 Output › API Export。");
    }
}
