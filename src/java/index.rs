//! 全项目类型索引。
//!
//! 把每个文件的 `Unit` 合成一张表，支持按「完整名 / 同包 / import / 唯一简单名」查找。
//! 没有类型系统，所以歧义时按固定优先级取第一个，并允许调用方查一次歧义告警。

use std::collections::HashMap;

use crate::java::parser::{parse_unit, ClassInfo, Unit};
use crate::model::{Annotation, TypeRef};

#[derive(Debug, Default)]
pub struct TypeIndex {
    classes: Vec<ClassInfo>,
    by_fqn: HashMap<String, usize>,
    by_simple: HashMap<String, Vec<usize>>,
}

/// 类在索引里的位置。
///
/// 解析器用它记录“一个类型名字写在哪份源码里”，避免把同一个简单名带到
/// 另一个类的作用域后解析成同名的另一个类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClassId(usize);

/// 一次类型解析的结果。
///
/// 之所以要区分"有依据的命中"和"只按简单名猜的"，是因为猜错比解析不出来更糟：
/// 猜错会把另一个类的字段贴上来，而调用方完全察觉不到。
pub enum Hit<'a> {
    /// 完整名 / 显式 import / 同包 / 通配 import 命中项目里的类。
    Exact(&'a ClassInfo),
    /// 没有 import 或同包佐证，只按简单名找到了候选。
    Fallback(&'a ClassInfo),
    /// 外部库类型：显式 import 指向项目外，或带点的完整名/嵌套类名在索引里没有。
    External,
    /// 完全找不到线索。
    Missing,
}

impl TypeIndex {
    /// 合并多个编译单元。同名 FQN 后者覆盖前者。
    pub fn build(units: Vec<Unit>) -> Self {
        let mut index = TypeIndex::default();
        for unit in units {
            for class in unit.classes {
                let position = index.classes.len();
                index.by_simple.entry(class.simple.clone()).or_default().push(position);
                index.by_fqn.insert(class.fqn.clone(), position);
                index.classes.push(class);
            }
        }
        index
    }

    /// 直接从源码构建（测试与 lib.rs 共用）。
    pub fn build_from_sources(sources: &[(String, String)]) -> Self {
        let units = sources.iter().map(|(path, text)| parse_unit(path, text)).collect();
        TypeIndex::build(units)
    }

    pub fn classes(&self) -> &[ClassInfo] {
        &self.classes
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    pub fn by_fqn(&self, fqn: &str) -> Option<&ClassInfo> {
        self.by_fqn.get(fqn).map(|i| &self.classes[*i])
    }

    /// 类的索引位置。输入必须来自同一个 `TypeIndex`。
    pub(crate) fn id_of(&self, class: &ClassInfo) -> ClassId {
        let id = self
            .by_fqn
            .get(&class.fqn)
            .copied()
            .unwrap_or_else(|| panic!("class {} is not in this TypeIndex", class.fqn));
        ClassId(id)
    }

    /// 按索引位置取类。`ClassId` 只能由 [`id_of`](Self::id_of) 产生。
    pub(crate) fn class(&self, id: ClassId) -> &ClassInfo {
        &self.classes[id.0]
    }

    /// 简单名是否对应多个类（用于日志告警，避免同一个名字反复报）。
    pub fn is_ambiguous(&self, simple: &str) -> bool {
        self.by_simple.get(simple).is_some_and(|list| list.len() > 1)
    }

    /// 解析一个类型引用。`from` 是引用所在的类，决定 import 与同包的作用域。
    ///
    /// 顺序遵循 Java 的解析规则：完整名 → 外部类.嵌套类 → 显式单类型 import → 同包 →
    /// 通配 import → 简单名。
    ///
    /// 关键点：
    /// - **显式 import 命中名字、但项目里没有这个类，是决定性的**：说明它是外部库类型，
    ///   不能再退化成"项目里同名类"。
    /// - **带点的名字是绝对引用**：完整名/嵌套类都没命中时就是外部类型，不再按简单名回退。
    pub fn resolve(&self, ty: &TypeRef, from: Option<&ClassInfo>) -> Hit<'_> {
        self.resolve_name(&ty.name, from)
    }

    /// [`resolve`](Self::resolve) 的名字版；`name` 可以是被泛型替换后的裸名字。
    pub(crate) fn resolve_name(&self, name: &str, from: Option<&ClassInfo>) -> Hit<'_> {
        let name = name.trim();
        if name.is_empty() {
            return Hit::Missing;
        }

        // 1. 完整名直接命中
        if let Some(class) = self.by_fqn(name) {
            return Hit::Exact(class);
        }

        // 2. `Foo.Bar`（外部类.嵌套类）：先解析外层，再拼 FQN
        if let Some((outer, rest)) = name.split_once('.') {
            if let Hit::Exact(base) = self.resolve_name(outer, from) {
                if let Some(class) = self.by_fqn(&format!("{}.{}", base.fqn, rest)) {
                    return Hit::Exact(class);
                }
            }
        }

        // 3. 带点的名字是绝对引用；索引里没有就是外部类型，不能再用 import/同包猜。
        if name.contains('.') {
            return Hit::External;
        }

        let simple = name;

        if let Some(from) = from {
            // 4. 显式单类型 import（Java 里它会遮蔽同包的通配可见性）
            let mut imported_outside = false;
            for import in &from.imports {
                if import.ends_with(".*") {
                    continue;
                }
                if import == simple || import.ends_with(&format!(".{simple}")) {
                    match self.by_fqn(import) {
                        Some(class) => return Hit::Exact(class),
                        None => imported_outside = true,
                    }
                }
            }
            if imported_outside {
                return Hit::External;
            }

            // 5. 同包
            let same_package =
                if from.package.is_empty() { simple.to_string() } else { format!("{}.{}", from.package, simple) };
            if let Some(class) = self.by_fqn(&same_package) {
                return Hit::Exact(class);
            }

            // 6. 通配 import：`a.b.*` + `Foo` → `a.b.Foo`
            for import in &from.imports {
                if let Some(base) = import.strip_suffix(".*") {
                    if let Some(class) = self.by_fqn(&format!("{base}.{simple}")) {
                        return Hit::Exact(class);
                    }
                }
            }
        }

        // 7. 只剩简单名这一条线索
        match self.by_simple.get(simple) {
            Some(list) if !list.is_empty() => Hit::Fallback(&self.classes[list[0]]),
            _ => Hit::Missing,
        }
    }

    /// [`resolve`](Self::resolve) 的宽松版：只关心"能不能拿到一个类"。
    ///
    /// `External` / `Missing` 都返回 `None`，绝不回退成同名猜测。
    pub fn find(&self, ty: &TypeRef, from: Option<&ClassInfo>) -> Option<&ClassInfo> {
        self.find_name(&ty.name, from)
    }

    /// [`find`](Self::find) 的名字版。
    pub(crate) fn find_name(&self, name: &str, from: Option<&ClassInfo>) -> Option<&ClassInfo> {
        match self.resolve_name(name, from) {
            Hit::Exact(class) | Hit::Fallback(class) => Some(class),
            Hit::External | Hit::Missing => None,
        }
    }

    /// 父类/接口链（含自身），最多 32 层；用于找类上的注解与继承字段。
    ///
    /// 顺序是自身 → superclass 链 → implements 的接口。Java 的接口可以多继承，
    /// 所以这里用显式栈 + visited，而不是只跟 `extends.first()`。
    pub fn class_chain<'a>(&'a self, class: &'a ClassInfo) -> Vec<&'a ClassInfo> {
        let mut chain: Vec<&ClassInfo> = Vec::new();
        let mut pending: Vec<&ClassInfo> = vec![class];

        while let Some(node) = pending.pop() {
            if chain.len() >= 32 {
                break;
            }
            if chain.iter().any(|found| std::ptr::eq(*found, node)) {
                continue;
            }
            chain.push(node);

            // 栈后进先出：先压接口、再压父类，保证父类先于接口被访问。
            for ty in node.implements.iter().rev() {
                if let Some(parent) = self.find(ty, Some(node)) {
                    pending.push(parent);
                }
            }
            for ty in node.extends.iter().rev() {
                if let Some(parent) = self.find(ty, Some(node)) {
                    pending.push(parent);
                }
            }
        }

        chain
    }

    /// 沿父类链找注解（先自身，再父类）。
    pub fn annotation_in_chain<'a>(&'a self, class: &'a ClassInfo, simple: &str) -> Option<&'a Annotation> {
        self.class_chain(class).into_iter().find_map(|node| node.annotation(simple))
    }

    /// 类自己或祖先是否带某个注解。
    pub fn has_annotation_in_chain(&self, class: &ClassInfo, simple: &str) -> bool {
        self.annotation_in_chain(class, simple).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> TypeIndex {
        let sources = vec![
            (
                "/p/com/acme/user/UserController.java".to_string(),
                r#"
package com.acme.user;
import com.acme.common.Result;
import com.acme.user.dto.UserDTO;
public class UserController extends BaseController {
    private Result<UserDTO> last;
}
"#
                .to_string(),
            ),
            (
                "/p/com/acme/user/BaseController.java".to_string(),
                r#"
package com.acme.user;
public abstract class BaseController {}
"#
                .to_string(),
            ),
            (
                "/p/com/acme/common/Result.java".to_string(),
                r#"
package com.acme.common;
public class Result<T> { private int code; }
"#
                .to_string(),
            ),
            (
                "/p/com/acme/user/dto/UserDTO.java".to_string(),
                r#"
package com.acme.user.dto;
public class UserDTO { private long id; }
"#
                .to_string(),
            ),
            (
                "/p/com/acme/other/UserDTO.java".to_string(),
                r#"
package com.acme.other;
public class UserDTO { private String name; }
"#
                .to_string(),
            ),
        ];
        TypeIndex::build_from_sources(&sources)
    }

    #[test]
    fn finds_by_package_import_and_fqn() {
        let index = index();
        let controller = index.by_fqn("com.acme.user.UserController").unwrap();

        let base = index.find(&TypeRef::named("BaseController"), Some(controller)).unwrap();
        assert_eq!(base.fqn, "com.acme.user.BaseController");

        let result = index.find(&TypeRef::named("Result"), Some(controller)).unwrap();
        assert_eq!(result.fqn, "com.acme.common.Result");

        let user = index.find(&TypeRef::named("UserDTO"), Some(controller)).unwrap();
        assert_eq!(user.fqn, "com.acme.user.dto.UserDTO", "显式 import 优先于同名类");
    }

    #[test]
    fn ambiguous_simple_names_are_reported_and_still_resolve() {
        let index = index();
        assert!(index.is_ambiguous("UserDTO"));
        let found = index.find(&TypeRef::named("UserDTO"), None).unwrap();
        assert!(found.fqn.ends_with("UserDTO"));
    }

    #[test]
    fn class_chain_is_bounded_and_ordered() {
        let index = index();
        let controller = index.by_fqn("com.acme.user.UserController").unwrap();
        let chain: Vec<&str> = index.class_chain(controller).iter().map(|c| c.simple.as_str()).collect();
        assert_eq!(chain, vec!["UserController", "BaseController"]);
    }

    #[test]
    fn unknown_types_resolve_to_none() {
        let index = index();
        assert!(index.find(&TypeRef::named("String"), None).is_none());
        assert!(index.find(&TypeRef::named(""), None).is_none());
    }

    #[test]
    fn explicit_external_import_is_not_guessed_as_a_same_named_class() {
        // 项目里有个同名 Page，但引用它的类显式 import 了 Spring Data 的 Page；
        // 这是外部类型，必须报 External，不能退回项目内那个 Page。
        let sources = vec![
            (
                "/p/com/acme/web/Page.java".to_string(),
                "package com.acme.web;\npublic class Page { private int total; }\n".to_string(),
            ),
            (
                "/p/com/acme/web/Ctl.java".to_string(),
                "package com.acme.web;\nimport org.springframework.data.domain.Page;\npublic class Ctl { private Page list; }\n"
                    .to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.web.Ctl").unwrap();
        assert!(matches!(index.resolve(&TypeRef::named("Page"), Some(ctl)), Hit::External));
        assert!(index.find(&TypeRef::named("Page"), Some(ctl)).is_none());
    }

    #[test]
    fn wildcard_import_still_resolves_a_project_class() {
        let sources = vec![
            (
                "/p/com/acme/dto/User.java".to_string(),
                "package com.acme.dto;\npublic class User { private long id; }\n".to_string(),
            ),
            (
                "/p/com/acme/web/Ctl.java".to_string(),
                "package com.acme.web;\nimport com.acme.dto.*;\npublic class Ctl { private User user; }\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.web.Ctl").unwrap();
        assert!(matches!(
            index.resolve(&TypeRef::named("User"), Some(ctl)),
            Hit::Exact(class) if class.fqn == "com.acme.dto.User"
        ));
    }

    #[test]
    fn class_chain_follows_implemented_interfaces() {
        let sources = vec![
            (
                "/p/com/acme/Api.java".to_string(),
                "package com.acme;\n@RestController\npublic interface Api {}\n".to_string(),
            ),
            (
                "/p/com/acme/Ctl.java".to_string(),
                "package com.acme;\npublic class Ctl implements Api {}\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.Ctl").unwrap();
        assert!(index.has_annotation_in_chain(ctl, "RestController"));
        let chain: Vec<&str> = index.class_chain(ctl).iter().map(|c| c.simple.as_str()).collect();
        assert_eq!(chain, vec!["Ctl", "Api"]);
    }

    #[test]
    fn qualified_external_name_is_not_guessed_as_a_same_package_class() {
        // 完整名是绝对引用：索引里没有就是外部类型，不能退化成同包的同名类。
        let sources = vec![
            (
                "/p/com/acme/web/User.java".to_string(),
                "package com.acme.web;\npublic class User { private String beta; }\n".to_string(),
            ),
            (
                "/p/com/acme/web/Ctl.java".to_string(),
                "package com.acme.web;\npublic class Ctl {}\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.web.Ctl").unwrap();
        assert!(matches!(index.resolve(&TypeRef::named("com.other.User"), Some(ctl)), Hit::External));
        assert!(index.find(&TypeRef::named("com.other.User"), Some(ctl)).is_none());
    }

    #[test]
    fn qualified_project_name_and_nested_class_still_resolve() {
        let sources = vec![
            (
                "/p/com/acme/dto/User.java".to_string(),
                "package com.acme.dto;\npublic class User { private long id; }\n".to_string(),
            ),
            (
                "/p/com/acme/web/Outer.java".to_string(),
                "package com.acme.web;\npublic class Outer { public static class Inner { private int value; } }\n"
                    .to_string(),
            ),
            (
                "/p/com/acme/web/Ctl.java".to_string(),
                "package com.acme.web;\npublic class Ctl {}\n".to_string(),
            ),
        ];
        let index = TypeIndex::build_from_sources(&sources);
        let ctl = index.by_fqn("com.acme.web.Ctl").unwrap();
        assert!(matches!(
            index.resolve(&TypeRef::named("com.acme.dto.User"), Some(ctl)),
            Hit::Exact(class) if class.fqn == "com.acme.dto.User"
        ));
        assert!(matches!(
            index.resolve(&TypeRef::named("Outer.Inner"), Some(ctl)),
            Hit::Exact(class) if class.fqn == "com.acme.web.Outer.Inner"
        ));
    }
}
