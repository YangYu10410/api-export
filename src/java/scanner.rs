//! 字符级扫描器。
//!
//! 不做词法分析成 token 流，而是提供"跳过 + 读取"的原子操作，让解析器保持单趟递归下降。
//! 所有方法都会先跳过空白与注释，除非名字里带 `_raw`。
//!
//! 设计约束：只处理 Java 语法里我们需要的子集；遇到不认识的构造，调用方负责 `bump()` 前进，
//! 绝不允许出现"既不前进也不返回"的死循环。

use std::collections::BTreeMap;

use crate::model::Javadoc;

#[derive(Debug, Clone)]
pub struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a str) -> Self {
        Scanner { src, pos: 0 }
    }

    pub fn src(&self) -> &'a str {
        self.src
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos.min(self.src.len());
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    pub fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    pub fn slice(&self, start: usize, end: usize) -> &'a str {
        let (start, end) = (start.min(self.src.len()), end.min(self.src.len()));
        if start >= end {
            return "";
        }
        &self.src[start..end]
    }

    /// 1-based line number at a byte position.
    pub fn line_at(&self, pos: usize) -> usize {
        let end = pos.min(self.src.len());
        1 + self.src.as_bytes()[..end].iter().filter(|byte| **byte == b'\n').count()
    }

    pub fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// 是否以 `s` 开头（不跳空白）。
    pub fn at(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    pub fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    /// 跳过空白与注释；返回途中遇到的最后一段 `/** ... */` 原文。
    pub fn skip_trivia_doc(&mut self) -> Option<String> {
        let mut doc = None;
        loop {
            if self.at_end() {
                break;
            }
            let c = self.peek().unwrap();
            if c.is_whitespace() {
                self.bump();
                continue;
            }
            if self.at("//") {
                while let Some(c) = self.bump() {
                    if c == '\n' {
                        break;
                    }
                }
                continue;
            }
            if self.at("/**") && !self.at("/**/") {
                let start = self.pos;
                self.pos += 3;
                while !self.at_end() && !self.at("*/") {
                    self.bump();
                }
                if self.at("*/") {
                    self.pos += 2;
                }
                doc = Some(self.slice(start, self.pos).to_string());
                continue;
            }
            if self.at("/*") {
                self.pos += 2;
                while !self.at_end() && !self.at("*/") {
                    self.bump();
                }
                if self.at("*/") {
                    self.pos += 2;
                }
                continue;
            }
            break;
        }
        doc
    }

    /// 跳过空白与注释，丢弃文档注释。
    pub fn skip(&mut self) {
        let _ = self.skip_trivia_doc();
    }

    /// 若接下来是 `s` 则消费并返回 true。
    pub fn eat(&mut self, s: &str) -> bool {
        self.skip();
        if self.rest().starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    pub fn eat_char(&mut self, c: char) -> bool {
        self.skip();
        if self.peek() == Some(c) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// 读取一个标识符（含 `$`、Unicode 字母数字）；不是标识符则不动。
    pub fn ident(&mut self) -> Option<String> {
        self.skip();
        let start = self.pos;
        let first = self.peek()?;
        if !(first.is_alphabetic() || first == '_' || first == '$') {
            return None;
        }
        let mut end = start;
        for (i, c) in self.src[start..].char_indices() {
            if i == 0 {
                end = start + c.len_utf8();
                continue;
            }
            if c.is_alphanumeric() || c == '_' || c == '$' {
                end = start + i + c.len_utf8();
            } else {
                break;
            }
        }
        self.pos = end;
        Some(self.slice(start, end).to_string())
    }

    /// 消费指定关键字；不是则回退。
    pub fn keyword(&mut self, kw: &str) -> bool {
        let save = self.pos;
        match self.ident() {
            Some(word) if word == kw => true,
            _ => {
                self.pos = save;
                false
            }
        }
    }

    /// `a.b.C` 形式的名字（至少一段）。
    pub fn qualified_name(&mut self) -> Option<String> {
        let mut name = self.ident()?;
        loop {
            let save = self.pos;
            self.skip();
            if self.at(".") && !self.at(".class") && !self.at("...") {
                let after_dot = self.pos + 1;
                self.pos = after_dot;
                match self.ident() {
                    Some(next) => {
                        name.push('.');
                        name.push_str(&next);
                        continue;
                    }
                    None => {
                        self.pos = save;
                        break;
                    }
                }
            }
            self.pos = save;
            break;
        }
        Some(name)
    }

    /// 字符串字面量，支持转义、文本块 `"""` 与 `"a" + "b"` 拼接。
    pub fn string_literal(&mut self) -> Option<String> {
        self.skip();
        let mut out = String::new();
        let mut any = false;
        loop {
            if !self.at("\"") {
                break;
            }
            any = true;
            if self.at("\"\"\"") {
                self.pos += 3;
                let start = self.pos;
                while !self.at_end() && !self.at("\"\"\"") {
                    self.bump();
                }
                out.push_str(self.slice(start, self.pos));
                if self.at("\"\"\"") {
                    self.pos += 3;
                }
            } else {
                self.pos += 1;
                while let Some(c) = self.bump() {
                    match c {
                        '\\' => {
                            if let Some(escaped) = self.bump() {
                                match escaped {
                                    'n' => out.push('\n'),
                                    't' => out.push('\t'),
                                    'r' => out.push('\r'),
                                    '"' => out.push('"'),
                                    '\'' => out.push('\''),
                                    '\\' => out.push('\\'),
                                    'u' => {
                                        // \uXXXX：消费 4 位十六进制
                                        let start = self.pos;
                                        for _ in 0..4 {
                                            if self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                                                self.bump();
                                            }
                                        }
                                        let hex = self.slice(start, self.pos);
                                        if let Ok(code) = u32::from_str_radix(hex, 16) {
                                            if let Some(ch) = char::from_u32(code) {
                                                out.push(ch);
                                            }
                                        }
                                    }
                                    other => out.push(other),
                                }
                            }
                        }
                        '"' => break,
                        other => out.push(other),
                    }
                }
            }
            // `"a" + "b"`
            let save = self.pos;
            self.skip();
            if self.at("+") {
                self.pos += 1;
                self.skip();
                if self.at("\"") {
                    continue;
                }
            }
            self.pos = save;
            break;
        }
        any.then_some(out)
    }

    /// 整数字面量（允许负号与下划线）。
    pub fn number(&mut self) -> Option<i64> {
        self.skip();
        let start = self.pos;
        if self.peek() == Some('-') {
            self.bump();
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '_' {
                self.bump();
            } else {
                break;
            }
        }
        let raw = self.slice(start, self.pos).replace('_', "");
        if raw.is_empty() || raw == "-" {
            self.pos = start;
            return None;
        }
        raw.parse::<i64>().ok()
    }

    /// 消费一对括号（当前为止必须正好是 `open`），内含的字符串/注释不会被误判。
    pub fn skip_balanced(&mut self, open: char, close: char) -> bool {
        self.skip();
        if self.peek() != Some(open) {
            return false;
        }
        self.bump();
        let mut depth = 1usize;
        while !self.at_end() {
            if self.at("//") || self.at("/*") {
                self.skip_trivia_doc();
                continue;
            }
            let Some(c) = self.bump() else { break };
            match c {
                '"' | '\'' => {
                    self.skip_quoted(c);
                    continue;
                }
                _ => {}
            }
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
            }
        }
        false
    }

    /// 消费泛型参数列表 `<...>`（支持嵌套）。
    pub fn skip_generic(&mut self) -> bool {
        self.skip();
        if self.peek() != Some('<') {
            return false;
        }
        self.bump();
        let mut depth = 1usize;
        while !self.at_end() {
            let Some(c) = self.bump() else { break };
            match c {
                '"' | '\'' => self.skip_quoted(c),
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// 跳过一段表达式，直到遇到 `stops` 中任意一个字符（深度 0 时），不消费该字符。
    pub fn skip_expression(&mut self, stops: &[char]) {
        let mut depth = 0i32;
        while !self.at_end() {
            if self.at("//") || self.at("/*") {
                self.skip_trivia_doc();
                continue;
            }
            let c = self.peek().unwrap();
            if depth == 0 && stops.contains(&c) {
                return;
            }
            match c {
                '"' | '\'' => {
                    self.bump();
                    self.skip_quoted(c);
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    self.bump();
                }
                ')' | ']' | '}' => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                    self.bump();
                }
                _ => {
                    self.bump();
                }
            }
        }
    }

    /// 已消费开引号后，跳到配对的引号（不处理转义以外的语义）。
    fn skip_quoted(&mut self, quote: char) {
        while let Some(c) = self.bump() {
            if c == '\\' {
                self.bump();
                continue;
            }
            if c == quote {
                return;
            }
        }
    }
}

/// 解析 Javadoc 原文（含 `/**` `*/`）为结构化信息。
pub fn parse_javadoc(raw: &str) -> Javadoc {
    let mut body = raw.trim();
    if let Some(rest) = body.strip_prefix("/**") {
        body = rest;
    }
    if let Some(rest) = body.strip_suffix("*/") {
        body = rest;
    }

    let mut desc_lines: Vec<String> = Vec::new();
    let mut params: BTreeMap<String, String> = BTreeMap::new();
    let mut ret = String::new();
    let mut in_tags = false;

    for raw_line in body.lines() {
        let line = raw_line.trim_start().trim_start_matches('*').trim();
        if let Some(rest) = line.strip_prefix('@') {
            in_tags = true;
            let (tag, tail) = match rest.find(char::is_whitespace) {
                Some(i) => (&rest[..i], rest[i..].trim()),
                None => (rest, ""),
            };
            match tag {
                "param" => {
                    let (name, text) = split_first_word(tail);
                    if !name.is_empty() {
                        params.insert(name.to_string(), text.to_string());
                    }
                }
                "return" | "returns" => ret = tail.to_string(),
                _ => {}
            }
            continue;
        }
        if !in_tags && !line.is_empty() {
            desc_lines.push(line.to_string());
        }
    }

    Javadoc { desc: desc_lines.join("\n").trim().to_string(), params, ret }
}

fn split_first_word(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(i) => (&text[..i], text[i..].trim()),
        None => (text, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_comments_and_keeps_the_last_doc() {
        let mut sc = Scanner::new("/* 普通 */ /** 文档 */ class A {}");
        let doc = sc.skip_trivia_doc().unwrap();
        assert!(doc.starts_with("/**"));
        assert_eq!(sc.ident().as_deref(), Some("class"));
    }

    #[test]
    fn reads_qualified_names_without_eating_class_literal() {
        let mut sc = Scanner::new("java.util.List<String>");
        assert_eq!(sc.qualified_name().as_deref(), Some("java.util.List"));
        assert!(sc.at("<"));

        let mut sc = Scanner::new("String.class");
        assert_eq!(sc.qualified_name().as_deref(), Some("String"));
        assert!(sc.at(".class"));
    }

    #[test]
    fn reads_strings_with_escapes_text_blocks_and_concat() {
        let mut sc = Scanner::new(r#""a\"b" + "\n""#);
        assert_eq!(sc.string_literal().as_deref(), Some("a\"b\n"));

        let mut sc = Scanner::new("\"\"\"\nline1\nline2\n\"\"\"");
        assert_eq!(sc.string_literal().as_deref(), Some("\nline1\nline2\n"));
    }

    #[test]
    fn skips_balanced_blocks_ignoring_braces_in_strings() {
        let mut sc = Scanner::new("{ \"}\" + { 1 } } tail");
        assert!(sc.skip_balanced('{', '}'));
        assert_eq!(sc.rest().trim(), "tail");
    }

    #[test]
    fn skip_expression_stops_at_top_level_separator() {
        let mut sc = Scanner::new("new Foo(a, b), next");
        sc.skip_expression(&[',']);
        assert!(sc.at(","));
    }

    #[test]
    fn parses_javadoc_description_tags_and_params() {
        let doc = parse_javadoc(
            "/**\n * 创建用户\n * 第二行\n *\n * @param name 用户名\n * @param age  年龄\n * @return 用户 id\n */",
        );
        assert_eq!(doc.desc, "创建用户\n第二行");
        assert_eq!(doc.params.get("name").map(String::as_str), Some("用户名"));
        assert_eq!(doc.params.get("age").map(String::as_str), Some("年龄"));
        assert_eq!(doc.ret, "用户 id");
    }

    #[test]
    fn javadoc_summary_without_tags() {
        let doc = parse_javadoc("/** 只有一行 */");
        assert_eq!(doc.desc, "只有一行");
        assert_eq!(doc.params.len(), 0);
    }
}
