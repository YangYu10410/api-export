# UserController

---
### 创建用户

> BASIC

**路径:** /api/users

**方法:** POST

**描述:**

创建用户

> REQUEST

**请求头:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| Content-Type | application/json | 否 |  |

**请求体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| name | string | 用户名 |
| age | int | 年龄 |
| role | string | 角色<br>ADMIN<br>MEMBER |

**请求示例:**

```json
{
  "name": "",
  "age": 0,
  "role": ""
}
```

> RESPONSE

**响应体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| code | int | 状态码 |
| message | string | 提示信息 |
| data | object | 数据 |
| &ensp;&ensp;&#124;─id | long | 用户 id |
| &ensp;&ensp;&#124;─name | string | 用户名 |
| &ensp;&ensp;&#124;─createdAt | string | 创建时间 |

**响应示例:**

```json
{
  "code": 0,
  "message": "",
  "data": {
    "id": 0,
    "name": "",
    "createdAt": ""
  }
}
```

---
### 查询用户

> BASIC

**路径:** /api/users/{id}

**方法:** GET

**描述:**

查询用户

> REQUEST

**路径参数:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| id |  | 是 |  |

> RESPONSE

**响应体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| code | int | 状态码 |
| message | string | 提示信息 |
| data | object | 数据 |
| &ensp;&ensp;&#124;─id | long | 用户 id |
| &ensp;&ensp;&#124;─name | string | 用户名 |
| &ensp;&ensp;&#124;─createdAt | string | 创建时间 |

**响应示例:**

```json
{
  "code": 0,
  "message": "",
  "data": {
    "id": 0,
    "name": "",
    "createdAt": ""
  }
}
```

---
### 删除用户

> BASIC

**路径:** /api/users/{id}

**方法:** DELETE

**描述:**

删除用户

> REQUEST

**路径参数:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| id |  | 是 |  |

---
### 用户列表

> BASIC

**路径:** /api/users

**方法:** GET

**描述:**

用户列表

> REQUEST

**查询参数:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| page | 1 | 是 |  |
| size | 20 | 是 |  |

> RESPONSE

**响应体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| code | int | 状态码 |
| message | string | 提示信息 |
| data | object[] | 数据 |
| &ensp;&ensp;&#124;─id | long | 用户 id |
| &ensp;&ensp;&#124;─name | string | 用户名 |
| &ensp;&ensp;&#124;─createdAt | string | 创建时间 |

**响应示例:**

```json
{
  "code": 0,
  "message": "",
  "data": [
    {
      "id": 0,
      "name": "",
      "createdAt": ""
    }
  ]
}
```

---
### 上传头像

> BASIC

**路径:** /api/users/avatar

**方法:** POST

**描述:**

上传头像

> REQUEST

**请求头:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| Content-Type | multipart/form-data | 否 |  |

**表单数据:**

| 名称 | 值 | 是否必需 | 类型 | 描述 |
| ------------ | ------------ | ------------ | ------------ | ------------ |
| file |  | 是 | file |  |

> RESPONSE

**响应体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| code | int | 状态码 |
| message | string | 提示信息 |
| data | string | 数据 |

**响应示例:**

```json
{
  "code": 0,
  "message": "",
  "data": ""
}
```
