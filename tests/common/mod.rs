//! 集成测试共用的 fixture 读取。
//!
//! 路径用 include_str! 内联，避免测试运行时依赖工作目录。

#![allow(dead_code)]

/// fixture 里所有 Java 源文件，路径按真实项目的形态给（用于 package/import 解析）。
pub fn sources() -> Vec<(String, String)> {
    vec![
        (
            "/p/com/acme/user/UserController.java".to_string(),
            include_str!("../fixtures/com/acme/user/UserController.java").to_string(),
        ),
        (
            "/p/com/acme/user/dto/CreateUserRequest.java".to_string(),
            include_str!("../fixtures/com/acme/user/dto/CreateUserRequest.java").to_string(),
        ),
        (
            "/p/com/acme/user/dto/UserDTO.java".to_string(),
            include_str!("../fixtures/com/acme/user/dto/UserDTO.java").to_string(),
        ),
        (
            "/p/com/acme/common/Result.java".to_string(),
            include_str!("../fixtures/com/acme/common/Result.java").to_string(),
        ),
    ]
}
