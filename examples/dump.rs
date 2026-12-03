//! 开发用：不开 IDE，直接把一个源码目录解析成 Markdown，方便对着真实项目排查。
//!
//! ```text
//! cargo run --example dump -- <源码根目录> [文件名过滤]
//! ```
//!
//! 例：`cargo run --example dump -- D:\proj\src UserController.java`
//!
//! 它和插件主流程走同一套解析/映射/渲染代码，只是把「读项目」换成了 `std::fs`，
//! 所以这里看到的 Markdown 与 IDE 里导出的一致。

use std::path::Path;

use api_export::java::TypeIndex;
use api_export::labels;
use api_export::markdown;
use api_export::spring::{Spring, SpringOptions};

fn walk(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // 跳过构建产物，避免把生成的源码也算进来。
            if matches!(name, "build" | "target" | "out") {
                continue;
            }
            walk(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("java") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.push((path.to_string_lossy().replace('\\', "/"), text));
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("用法: cargo run --example dump -- <源码根目录> [文件名过滤]");
    let filter = args.next();

    let mut sources = Vec::new();
    walk(Path::new(&root), &mut sources);
    eprintln!("读到 {} 个 .java", sources.len());

    let index = TypeIndex::build_from_sources(&sources);
    let options = SpringOptions::default();
    let spring = Spring::new(&index, &options);

    let mut printed = 0usize;
    for class in spring.controllers() {
        if let Some(filter) = &filter {
            if !class.file.ends_with(filter.as_str()) {
                continue;
            }
        }
        let docs = spring.collect(class);
        if docs.is_empty() {
            continue;
        }
        print!("{}", markdown::render_file(&class.simple, &docs, &labels::ZH));
        printed += 1;
    }
    eprintln!("导出 {printed} 个 Controller");
}
