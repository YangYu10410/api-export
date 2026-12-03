package com.acme.user.dto;

import java.time.LocalDateTime;

/**
 * 用户信息
 */
public class UserDTO {

    /**
     * 用户 id
     */
    private long id;

    /**
     * 用户名
     */
    private String name;

    /**
     * 创建时间
     */
    private LocalDateTime createdAt;
}
