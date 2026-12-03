//! Java 源码解析。
//!
//! 三个层次：
//! - [`scanner`]：字符级原子操作（跳过注释/字符串、读标识符、括号匹配、Javadoc）。
//! - [`parser`]：编译单元 → `Unit`（类、字段、方法、注解、泛型）。
//! - [`index`]：全项目类型索引，支持按名字找类。
//!
//! 这里**没有**类型检查与推断，只做结构识别。

pub mod index;
pub mod parser;
pub mod scanner;

pub use index::TypeIndex;
pub use parser::{parse_unit, ClassInfo, ClassKind, FieldDecl, MethodDecl, ParamDecl, Unit};
pub use scanner::{parse_javadoc, Scanner};
