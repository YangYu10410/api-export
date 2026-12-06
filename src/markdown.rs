//! `ApiDoc` → Markdown。
//!
//! 版式见 `docs/SPEC.md` §3.2：一个 Controller 一个文件，接口之间用 `---` 分隔。
//! 不追求与 easy-yapi 逐字节一致（它的模板有若干空行是渲染残留），只保证结构、表头、单元格内容一致。

use crate::labels::Labels;
use crate::model::{ApiDoc, Field, Param};
use crate::schema;

/// 渲染一个 Controller 的文件内容。
pub fn render_file(controller: &str, docs: &[ApiDoc], labels: &Labels) -> String {
    let mut lines: Vec<String> = vec![format!("# {controller}")];
    for doc in docs {
        push_doc(&mut lines, doc, labels);
    }
    finish(lines)
}

/// 由类描述生成文件名（不含 `.md`）。规则见 `docs/SPEC.md` §3.1。
pub fn file_stem(controller_desc: &str, controller: &str) -> String {
    let first_line = controller_desc
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");

    let cleaned: String = first_line
        .chars()
        .filter(|c| !matches!(c, '*' | '`' | '#' | '[' | ']' | '_'))
        .collect();
    let cleaned = trim_trailing_punctuation(&cleaned);

    let mut out = String::new();
    for ch in cleaned.chars() {
        if matches!(ch, '\\' | '/' | ':' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('-');
        } else {
            out.push(ch);
        }
    }

    let out = trim_trailing_punctuation(out.trim()).trim_matches('.').trim().to_string();
    if out.is_empty() {
        return controller.chars().take(80).collect();
    }
    let truncated: String = out.chars().take(80).collect();
    trim_trailing_punctuation(truncated.trim()).trim_matches('.').trim().to_string()
}

/// 去掉文件名末尾的句末标点（中英文句号、问号、感叹号、分号、冒号、逗号、省略号）。
fn trim_trailing_punctuation(value: &str) -> &str {
    value.trim_end_matches(|ch: char| {
        matches!(
            ch,
            '.' | '。' | '．' | '!' | '！' | '?' | '？' | ';' | '；' | ':' | '：' | ',' | '，' | '、' | '…'
        )
    })
}

fn push_doc(lines: &mut Vec<String>, doc: &ApiDoc, labels: &Labels) {
    lines.push(String::new());
    lines.push("---".to_string());
    lines.push(format!("### {}", display_name(doc)));
    lines.push(String::new());
    lines.push(format!("> {}", labels.basic));
    lines.push(String::new());
    lines.push(format!("**{}:** {}", labels.path, doc.path));
    lines.push(String::new());
    lines.push(format!("**{}:** {}", labels.method, doc.method.as_str()));

    if !doc.desc.trim().is_empty() {
        lines.push(String::new());
        lines.push(format!("**{}:**", labels.desc));
        lines.push(String::new());
        for line in doc.desc.trim().lines() {
            lines.push(line.to_string());
        }
    }

    lines.push(String::new());
    lines.push(format!("> {}", labels.request));
    lines.push(String::new());

    push_params(lines, labels.headers, &doc.effective_headers(), Column::Value, labels);
    push_params(lines, labels.path_params, &doc.path_params, Column::Value, labels);
    push_params(lines, labels.query, &doc.query, Column::Value, labels);
    push_params(lines, labels.form, &doc.form, Column::Form, labels);

    if let Some(body) = &doc.body {
        lines.push(format!("**{}:**", labels.body));
        lines.push(String::new());
        push_field_table(lines, &schema::body_rows(body), labels);
        lines.push(String::new());
        push_demo(lines, labels.demo, body);
    }

    if let Some(response) = &doc.response {
        lines.push(String::new());
        lines.push(format!("> {}", labels.response));
        lines.push(String::new());
        lines.push(format!("**{}:**", labels.response_body));
        lines.push(String::new());
        push_field_table(lines, &schema::body_rows(response), labels);
        lines.push(String::new());
        push_demo(lines, labels.response_demo, response);
    }
}

fn push_demo(lines: &mut Vec<String>, title: &str, field: &Field) {
    lines.push(format!("**{title}:**"));
    lines.push(String::new());
    lines.push("```json".to_string());
    for line in schema::demo_json(field).lines() {
        lines.push(line.to_string());
    }
    lines.push("```".to_string());
}

#[derive(Clone, Copy)]
enum Column {
    /// name / value / required / desc
    Value,
    /// name / value / required / type / desc
    Form,
}

fn push_params(lines: &mut Vec<String>, title: &str, params: &[Param], column: Column, labels: &Labels) {
    if params.is_empty() {
        return;
    }
    lines.push(format!("**{title}:**"));
    lines.push(String::new());

    match column {
        Column::Value => {
            let rows = params
                .iter()
                .map(|param| {
                    vec![
                        param.name.clone(),
                        param.value.clone(),
                        required_label(param.required, labels).to_string(),
                        param.desc.clone(),
                    ]
                })
                .collect();
            push_table(lines, &[labels.col_name, labels.col_value, labels.col_required, labels.col_desc], rows);
        }
        Column::Form => {
            let rows = params
                .iter()
                .map(|param| {
                    vec![
                        param.name.clone(),
                        param.value.clone(),
                        required_label(param.required, labels).to_string(),
                        if param.is_file { "file".to_string() } else { "text".to_string() },
                        param.desc.clone(),
                    ]
                })
                .collect();
            push_table(
                lines,
                &[labels.col_name, labels.col_value, labels.col_required, labels.col_type, labels.col_desc],
                rows,
            );
        }
    }
    lines.push(String::new());
}

fn push_field_table(lines: &mut Vec<String>, rows: &[(String, String, String)], labels: &Labels) {
    if rows.is_empty() {
        return;
    }
    let rows = rows.iter().map(|(name, ty, desc)| vec![name.clone(), ty.clone(), desc.clone()]).collect();
    push_table(lines, &[labels.col_name, labels.col_type, labels.col_desc], rows);
}

fn push_table(lines: &mut Vec<String>, headers: &[&str], rows: Vec<Vec<String>>) {
    if rows.is_empty() {
        return;
    }
    lines.push(format!("| {} |", headers.join(" | ")));
    let separator: Vec<&str> = headers.iter().map(|_| "------------").collect();
    lines.push(format!("| {} |", separator.join(" | ")));
    for row in rows {
        let cells: Vec<String> = row.iter().map(|cell| escape_cell(cell)).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
}

fn escape_cell(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        match ch {
            '|' => out.push_str("\\|"),
            '\n' | '\r' => out.push_str("<br>"),
            other => out.push(other),
        }
    }
    out
}

fn required_label(required: bool, labels: &Labels) -> &'static str {
    if required { labels.yes } else { labels.no }
}

fn display_name(doc: &ApiDoc) -> String {
    if doc.name.trim().is_empty() {
        format!("{} {}", doc.method.as_str(), doc.path)
    } else {
        doc.name.trim().to_string()
    }
}

/// 合并多余空行、去掉结尾空行、补一个换行。
fn finish(lines: Vec<String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if line.is_empty() && out.last().is_some_and(|last: &String| last.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::{EN, ZH};
    use crate::model::{HttpMethod, Kind, Param};

    fn doc() -> ApiDoc {
        ApiDoc {
            controller: "UserController".into(),
            controller_desc: "用户接口".into(),
            name: "创建用户".into(),
            desc: "创建用户".into(),
            path: "/api/users".into(),
            method: HttpMethod::Post,
            headers: Vec::new(),
            path_params: vec![Param::new("id").with_desc("用户 id").as_required()],
            query: vec![Param::new("verbose")],
            form: Vec::new(),
            body: Some(Field::object(
                "",
                vec![Field::new("name", Kind::String).with_desc("用户名").as_required(), Field::new("age", Kind::Int)],
            )),
            response: Some(Field::object(
                "",
                vec![Field::new("code", Kind::Int), Field::object("data", vec![Field::new("id", Kind::Long)])],
            )),
            ..ApiDoc::default()
        }
    }

    #[test]
    fn renders_all_sections_in_order() {
        let text = render_file("UserController", &[doc()], &ZH);
        assert!(text.starts_with("# UserController\n"));
        let order = ["### 创建用户", "> BASIC", "**路径:** /api/users", "**方法:** POST", "> REQUEST", "**请求头:**"];
        let mut at = 0;
        for needle in order {
            let found = text[at..].find(needle).unwrap_or_else(|| panic!("缺少 {needle}\n{text}"));
            at += found;
        }
        assert!(text.contains("| 名称 | 值 | 是否必需 | 描述 |"));
        assert!(text.contains("| Content-Type | application/json | 否 |  |"));
        assert!(text.contains("| id |  | 是 | 用户 id |"));
        assert!(text.contains("| name | string | 用户名 |"));
        assert!(text.contains("**请求示例:**"));
        assert!(text.contains("> RESPONSE"));
        assert!(text.contains("| &ensp;&ensp;&#124;─id | long |  |"));
        assert!(text.ends_with("```\n"));
    }

    #[test]
    fn english_labels_switch() {
        let text = render_file("UserController", &[doc()], &EN);
        assert!(text.contains("**Path:** /api/users"));
        assert!(text.contains("| name | value | required | desc |"));
        assert!(text.contains("| Content-Type | application/json | NO |  |"));
        assert!(text.contains("**Request Demo:**"));
    }

    #[test]
    fn unnamed_endpoint_falls_back_to_method_and_path() {
        let mut doc = doc();
        doc.name = String::new();
        let text = render_file("UserController", &[doc], &ZH);
        assert!(text.contains("### POST /api/users"));
    }

    #[test]
    fn void_response_omits_the_response_section() {
        let mut doc = doc();
        doc.response = None;
        let text = render_file("UserController", &[doc], &ZH);
        assert!(!text.contains("> RESPONSE"));
    }

    #[test]
    fn cells_escape_pipes_and_newlines() {
        let mut param = Param::new("a|b").as_required();
        param.desc = "第一行\n第二行".into();
        let mut doc = doc();
        doc.query = vec![param];
        let text = render_file("UserController", &[doc], &ZH);
        assert!(text.contains("| a\\|b |  | 是 | 第一行<br>第二行 |"));
    }

    #[test]
    fn file_stem_sanitizes_and_falls_back() {
        assert_eq!(file_stem("用户接口", "UserController"), "用户接口");
        assert_eq!(file_stem("", "UserController"), "UserController");
        assert_eq!(file_stem("a/b:c", "X"), "a-b-c");
        assert_eq!(file_stem("  ", "X"), "X");
        assert!(file_stem(&"长".repeat(200), "X").chars().count() <= 80);
        assert_eq!(
            file_stem("API Export 手工验收 Controller。", "UserController"),
            "API Export 手工验收 Controller"
        );
        assert_eq!(file_stem("用户接口！？", "X"), "用户接口");
        assert_eq!(file_stem("接口：", "X"), "接口");
        assert_eq!(file_stem("a/b:c?", "X"), "a-b-c");
    }
}
