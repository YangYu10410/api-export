package com.acme.user;

import com.acme.common.Result;
import com.acme.user.dto.CreateUserRequest;
import com.acme.user.dto.UserDTO;
import org.springframework.web.bind.annotation.*;
import org.springframework.web.multipart.MultipartFile;

/**
 * 用户接口
 */
@RestController
@RequestMapping(path = "/api/users")
public class UserController {

    /**
     * 创建用户
     *
     * @param body 请求体
     */
    @PostMapping
    public Result<UserDTO> create(@RequestBody CreateUserRequest body) {
        return null;
    }

    /**
     * 查询用户
     */
    @GetMapping("/{id}")
    public Result<UserDTO> get(@PathVariable("id") long id) {
        return null;
    }

    /**
     * 删除用户
     */
    @DeleteMapping("/{id}")
    public void delete(@PathVariable long id) {
    }

    /**
     * 用户列表
     */
    @GetMapping
    public Result<java.util.List<UserDTO>> list(
            @RequestParam(value = "page", defaultValue = "1") int page,
            @RequestParam(value = "size", defaultValue = "20") int size) {
        return null;
    }

    /**
     * 上传头像
     */
    @PostMapping("/avatar")
    public Result<String> upload(@RequestParam("file") MultipartFile file) {
        return null;
    }

    /**
     * 不是接口的方法，不应出现在导出结果里
     */
    public void helper(String ignored) {
    }

    private static String secret;
}
