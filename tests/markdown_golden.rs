//! Markdown 输出：与 `tests/fixtures/expected/` 下的期望文件逐字节比较。
//!
//! 如果首次运行发现只是排版差异（例如空行），请人工确认内容无误后更新 fixture；
//! 差异信息会打印在失败信息里。

mod common;

use api_export::java::TypeIndex;
use api_export::labels;
use api_export::markdown;
use api_export::spring::{Spring, SpringOptions};

fn render(zh: bool) -> String {
    let index = TypeIndex::build_from_sources(&common::sources());
    let options = SpringOptions::default();
    let spring = Spring::new(&index, &options);
    let class = index.by_fqn("com.acme.user.UserController").expect("controller");
    let docs = spring.collect(class);
    let labels = if zh { &labels::ZH } else { &labels::EN };
    markdown::render_file("UserController", &docs, labels)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn matches_the_expected_markdown() {
    let actual = normalize(&render(true));
    let expected = normalize(include_str!("fixtures/expected/user-controller.md"));
    assert_eq!(actual, expected, "\n--- 实际输出 ---\n{actual}\n--- 期望文件 ---\n{expected}");
}

#[test]
fn key_sections_are_present() {
    let text = render(true);
    for needle in [
        "# UserController",
        "> BASIC",
        "**路径:** /api/users/{id}",
        "**方法:** DELETE",
        "> REQUEST",
        "**请求头:**",
        "**路径参数:**",
        "**查询参数:**",
        "**表单数据:**",
        "**请求体:**",
        "**请求示例:**",
        "> RESPONSE",
        "**响应体:**",
        "**响应示例:**",
    ] {
        assert!(text.contains(needle), "缺少 {needle}");
    }
    assert!(!text.contains("helper"), "非接口方法不应出现");
}

#[test]
fn english_labels_render() {
    let text = render(false);
    assert!(text.contains("**Path:** /api/users"));
    assert!(text.contains("| name | value | required | desc |"));
    assert!(text.contains("**Request Body:**"));
}
