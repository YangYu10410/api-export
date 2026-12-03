package com.acme.user.dto;

import javax.validation.constraints.NotBlank;

/**
 * 创建用户的请求
 */
public class CreateUserRequest {

    /**
     * 用户名
     */
    @NotBlank
    private String name;

    /**
     * 年龄
     */
    private Integer age;

    /**
     * 角色
     */
    private Role role;

    enum Role {
        ADMIN,
        MEMBER
    }
}
