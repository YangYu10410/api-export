//! 中英文文案。
//!
//! 语言由 `host::locale()` 决定（`zh-CN` 这类以 `zh` 开头则用中文），
//! 但本模块本身是纯函数，不调用 host，方便单测。

/// 一套文案。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Labels {
    pub zh: bool,
    // 小节
    pub basic: &'static str,
    pub request: &'static str,
    pub response: &'static str,
    // 字段
    pub path: &'static str,
    pub method: &'static str,
    pub desc: &'static str,
    pub headers: &'static str,
    pub path_params: &'static str,
    pub query: &'static str,
    pub form: &'static str,
    pub body: &'static str,
    pub response_body: &'static str,
    pub demo: &'static str,
    pub response_demo: &'static str,
    // 表头
    pub col_name: &'static str,
    pub col_value: &'static str,
    pub col_required: &'static str,
    pub col_type: &'static str,
    pub col_desc: &'static str,
    // 布尔
    pub yes: &'static str,
    pub no: &'static str,
}

pub static ZH: Labels = Labels {
    zh: true,
    basic: "BASIC",
    request: "REQUEST",
    response: "RESPONSE",
    path: "路径",
    method: "方法",
    desc: "描述",
    headers: "请求头",
    path_params: "路径参数",
    query: "查询参数",
    form: "表单数据",
    body: "请求体",
    response_body: "响应体",
    demo: "请求示例",
    response_demo: "响应示例",
    col_name: "名称",
    col_value: "值",
    col_required: "是否必需",
    col_type: "类型",
    col_desc: "描述",
    yes: "是",
    no: "否",
};

pub static EN: Labels = Labels {
    zh: false,
    basic: "BASIC",
    request: "REQUEST",
    response: "RESPONSE",
    path: "Path",
    method: "Method",
    desc: "Desc",
    headers: "Headers",
    path_params: "Path Params",
    query: "Query",
    form: "Form",
    body: "Request Body",
    response_body: "Body",
    demo: "Request Demo",
    response_demo: "Response Demo",
    col_name: "name",
    col_value: "value",
    col_required: "required",
    col_type: "type",
    col_desc: "desc",
    yes: "YES",
    no: "NO",
};

impl Labels {
    /// 依 BCP 47 语言标记选文案。
    pub fn for_locale(tag: &str) -> &'static Labels {
        if tag.trim().to_ascii_lowercase().starts_with("zh") {
            &ZH
        } else {
            &EN
        }
    }

    /// 当前 IDE 语言下的文案。
    ///
    /// `host::locale()` 返回 BCP 47 标签（如 `zh-CN`），返回类型是 `String`（v0.1.57 已核实）。
    pub fn current() -> &'static Labels {
        Self::for_locale(&openidea_plugin::host::locale())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_chinese_for_zh_variants() {
        assert_eq!(Labels::for_locale("zh-CN").path, "路径");
        assert_eq!(Labels::for_locale("zh-TW").col_name, "名称");
        assert_eq!(Labels::for_locale("en-US").path, "Path");
        assert_eq!(Labels::for_locale("").path, "Path");
    }
}
