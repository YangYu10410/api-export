# 行为规格（实现契约）

本文件定义插件"算什么、输出什么"。改代码前先改这里；改这里要同步改 fixture 与 golden。

---

## 1. Spring 解析

### 1.1 Controller 判定
一个类算 Controller，当且仅当它（或其父类/接口链）带有关注解之一：
- `@RestController`
- `@Controller`

注解名可写全限定名或简单名，比较时只看简单名（`org.springframework.web.bind.annotation.RestController` 与 `RestController` 等价）。
设置项 `controllerAnnotations` 可追加注解（逗号分隔，如 `@ApiController`）。

### 1.2 路径合成

```
最终路径 = combine(类级路径, 方法级路径)      // 笛卡尔积
```

- 类级：沿 `extends` / `implements` 链向上找第一个 `@RequestMapping`；取 `value` 属性，没有则取 `path`，都没有则取注解的单个位置参数（`@RequestMapping("/user")`）。
- 方法级：`@GetMapping` / `@PostMapping` / `@PutMapping` / `@DeleteMapping` / `@PatchMapping` / `@RequestMapping`，取值规则同上。
- 路径值可以是字符串字面量，也可以是 `static final String` 常量：同文件、跨文件、接口常量、`+` 拼接都支持。
- 常量解析失败（缺失/循环/歧义）→ 记 warning，跳过该接口，不输出原文。
- 任一侧是数组（`{"/a","/b"}`）→ 交叉展开成多个接口。
- 空路径按 `""` 处理；类级空 + 方法级 `/a` → `/a`。
- `combine`：类 `/api/**` + 方法 `/users` → `/api/users`；类 `/api/*` + 方法 `/users` → `/api/users`；根 catch-all `/**` + 方法路径、类路径里的 `{*var}` + 非空方法路径暂不支持，记 warning 并跳过。
- 扩展名模式（如 `/*.html`）不在本版范围。
- `normalize`：去首尾空白；保证以 `/` 开头；连续 `/` 合并为一个；去尾 `/`；不再替换 `*`、`[]`、`+`、`{}`、空格等字符。

### 1.2.1 方法映射继承

- 方法级映射沿 `extends` / `implements` 链继承。
- 实现类自己有映射 → 以自身为准。
- 实现类重写但没写映射 → 继承祖先映射；参数、返回类型、Javadoc 用实现类。参数注解不跨方法复制，override 需要自己写 `@PathVariable` / `@RequestBody` 等。
- 实现类没有重写 → 直接继承祖先方法。
- 签名：方法名 + 参数个数 + 参数简单名 + 数组维度；精确匹配不到时，若同名字/同参数个数的候选唯一，按兜底匹配。
- 多个接口声明同一方法映射 → 取 class_chain 顺序第一个，记 warning。
- 常量按声明映射的类解析，不按最终 Controller 解析。
- 重载方法不合并；不同参数签名分别导出。

### 1.2.2 组合注解

- 直接映射注解：`@GetMapping` / `@PostMapping` / `@PutMapping` / `@DeleteMapping` / `@PatchMapping` / `@RequestMapping`。
- 自定义注解的声明上带上述映射注解时，按组合注解处理。
- 支持同文件与跨文件注解声明；按注解的 import / 同包规则解析。
- 元注解递归最多 3 层；检测到循环或找不到映射时忽略该注解。
- 使用处的 `value` / `path` / `method` 覆盖元注解上的值。
- `@AliasFor` 只支持指向 `@RequestMapping` 的 `attribute`（`path` / `method` 等）；指向其他注解的别名不处理。
- 同一元素上有多个映射注解时取源码顺序第一个；普通非映射注解不参与。
- 注解元素的 `default` 值不参与合并；路径/方法必须显式写在元注解或使用处。
- 只解析项目源码里的注解声明；第三方 JAR 里的组合注解不解析。
- 无法解析的组合注解按「没有映射」处理，不阻断其他接口。

### 1.3 HTTP 方法
1. `@Get/Post/Put/Delete/PatchMapping` → 对应方法（按注解名）。
2. `@RequestMapping(method = RequestMethod.X)` → 取全部枚举值；兼容 `method = {RequestMethod.GET, ...}`。
3. 类级和方法级都写了动词 → 去重并集，类级动词在前；每个动词生成一条接口。
4. 只有一侧写了动词 → 继承那一侧。
5. 两侧都没写 → `POST`（与 easy-yapi 一致）。

### 1.4 参数分类（按顺序，先命中者生效）

| 顺序 | 条件 | 归类 |
|---|---|---|
| 0 | 类型是 `HttpServletRequest`/`HttpServletResponse`/`BindingResult`/`Model`/`ModelMap`/`ModelAndView` | 丢弃 |
| 1 | `@RequestBody` | body（构造字段树） |
| 2 | `@ModelAttribute` | GET → query（展开字段）；其它 → form |
| 3 | `@RequestHeader` | header |
| 4 | `@PathVariable` | path 参数 |
| 5 | `@CookieValue` | 不成为参数；把 `需要 Cookie: <name>` 追加到接口描述 |
| 6 | `@RequestParam` | query（任何方法都算 query）；类型是文件时进 form 并标 `file` |
| 7 | `@RequestPart` 或类型是 `MultipartFile`/`MultipartFile[]` | form，`type=file` |
| 8 | 无注解 + 简单类型（基本类型/包装/String/日期/枚举/BigDecimal/UUID） | query（任何方法） |
| 9 | 无注解 + 复合对象 | GET → 展开成多个 query；其它 → 展开成 form（`type=text`） |

参数名：注解的 `value` > `name` > 源码里的形参名。
必填：`required=false` → 否；否则默认 **是**；再被 `@NotNull`/`@NotBlank`/`@NotEmpty`/`@NonNull` 强制为是。
默认值：注解 `defaultValue`，过滤 Spring 的哨兵值（含 `\n`、`\t` 或明显是 `ValueConstants.DEFAULT_NONE` 的串）。

### 1.5 响应
- 返回类型 `void` → 无响应体（`res_body` 为空串）。
- `ResponseEntity<T>` / `HttpEntity<T>` / `Mono<T>` → 取 `T`；`Flux<T>` → `List<T>`。
- 业务包装（`Result<T>` 等）**不自动拆**，按真实结构输出（与 easy-yapi 默认一致）。

---

## 2. 类型与字段解析

### 2.1 `TypeRef` → 字段树
| Java 类型 | Kind |
|---|---|
| `byte/short/int/long/char/Integer/Long/Short/Byte` | `int` / `long`（int 族为 int，long 族为 long） |
| `float/double/Float/Double/BigDecimal` | `number` |
| `boolean/Boolean` | `boolean` |
| `String/CharSequence/UUID/Date/LocalDate/LocalDateTime/LocalTime/Instant/Timestamp/ObjectId/URI/URL` | `string` |
| `List/Set/Collection/Iterable/*List/*Set/数组` | `array`（元素类型递归） |
| `Map/*Map` | `map` |
| `Optional<T>` | `T` |
| `Object` / 未知类型 | `object`（无字段） |
| 项目内类 | `object` + 字段 |
| 枚举 | `string` + `enum` 值列表 |

### 2.1.1 类型解析与外部类型

简单名按 Java 的作用域规则解析：完整名 → 显式单类型 import → 同包 → 通配 import → 简单名。

带点的名字（`com.foo.User`、`Outer.Inner`）是绝对引用：完整名/嵌套类都没命中时按外部类型处理，
不再退回同包/import 的同名类。

- **显式 import 命中名字、但项目里没有这个类** → 判定为外部库类型（如
  `import org.springframework.data.domain.Page;`），**不再退回项目内的同名类**。
  旧实现会退回，导致 `Page<ModelResp>` 被解析成项目里另一个 `Page`，字段整段是错的。
- 只剩简单名一条线索、且存在多个同名候选时**不猜**，退化成 `object`。
- 第三方分页容器按约定形态输出（项目里真有同名类时以项目类为准，走上面的正常展开）：

  | 容器 | 输出 |
  |---|---|
  | Spring Data `Page` / `PageImpl` | 对象：`content: T[]`、`totalElements`、`totalPages`、`number`、`size`、`numberOfElements`、`first`、`last`、`empty` |
  | Spring Data `Slice` | 对象：`content: T[]`、`number`、`size`、`numberOfElements`、`first`、`last`、`hasNext`、`hasPrevious` |
  | MyBatis-Plus `IPage` / `Page` | 对象：`records: T[]`、`total`、`size`、`current`、`pages` |
  | Spring Data `Window` | 元素数组 `T[]` |

  `Page` 同名：按显式 import / 全限定名 / 通配 import 区分 Spring Data 与 MyBatis-Plus；没有线索时按 `T[]`。
  只输出顶层分页元数据，不展开 `pageable` / `sort`；字段名是约定形态，不是从 JAR 解析。

  **用户类型结构（`typeShapes`）**：设置项是多行 JSON，可按 FQN / 简单名给外部类型补字段。
  - 匹配顺序：FQN → 显式/通配 import 能确定的 FQN → 简单名。
  - 合并：项目内解析字段、内置分页字段保留；用户同名字段覆盖，新字段追加；`T` / `T[]` 对应当前类型的第一个泛型实参。
  - 外部自定义容器没有内置字段时，配置里要用 `T[]` 指明元素字段；否则只输出配置字段。
  - 外部父类：配置的父类字段合并到子类，子类同名字段优先。
  - 请求参数：外部方法参数展开时使用配置字段；`@RequestParam` 修饰的复合对象仍按单个参数处理。
  - 非法配置：记录 warning 并回退到内置/普通解析。

### 2.2 字段来源与顺序
1. 父类字段在前，子类字段在后；同名以子类为准（去掉父类那条）。
2. 接口里的常量/字段不展开。
3. 跳过：`static`、`transient`、`@JsonIgnore`、`@JsonBackReference`。
4. `record` 的组件视为字段（带类型与 Javadoc `@param`）。
5. 字段名可用 `@JsonProperty("x")` / `@SerializedName` 改名；`@JsonNaming` 不支持。

### 2.3 描述来源（优先级从高到低）
字段：`@ApiModelProperty(notes)` > `@ApiModelProperty(value)` > `@Schema(description)` > 字段 Javadoc > 空。
方法：`@ApiOperation(value)` 作为接口名候选（优先 Javadoc 首行，其次方法名）；`@ApiOperation(notes)` 作为描述补充。
类：`@Api(tags/value)` 其次 Javadoc 首行，用作文件名与 YAPI 分类描述。

### 2.4 泛型与继承
- 类级类型参数在展开字段时替换：`Page<User>` 里的 `T` → `User`。
- 泛型实参的简单名按**实参书写处**（Controller/DTO 文件）的 import/同包解析，不随被展开的包装类改变；
  嵌套实参和父类实参同理。
- 父类带参数时按子类实参替换（`class UserPage extends Page<User>`）。
- 未提供的类型参数 → `object`。

### 2.5 深度与循环
- 深度上限 `maxDepth`（默认 10）；超限输出空 `object`。
- 循环引用（当前路径上出现过同一 FQN）→ 输出空 `object`。
- 集合里的元素同样受深度约束。

---

## 3. Markdown 输出

### 3.1 文件
- 路径：`<markdownDir>/<文件名>.md`；`markdownDir` 默认 `docs`。
- 文件名：类 Javadoc 首行（去掉 markdown 标记、首尾空白和末尾句末标点）> 类简单名；把 `\ / : * ? " < > |` 替换为 `-`；长度截到 80 字符；空则用简单名。
- 编码 UTF-8，换行 `\n`。

### 3.2 结构（单 Controller 一个文件）

````markdown
# {类名}

---
### {接口名}

> BASIC

**路径:** /api/users

**方法:** POST

**描述:**

{描述，可空，空则整段省略}

> REQUEST

**请求头:**

| 名称 | 值 | 是否必需 | 描述 |
| ------------ | ------------ | ------------ | ------------ |
| Content-Type | application/json | 否 |  |

**路径参数:**

| 名称 | 值 | 是否必需 | 描述 |
| ...

**查询参数:**

| ...
**表单数据:**

| 名称 | 值 | 是否必需 | 类型 | 描述 |
| ...

**请求体:**

| 名称 | 类型 | 描述 |
| ------------ | ------------ | ------------ |
| name | string | 用户名 |
| &ensp;&ensp;&#124;─id | long |  |

**请求示例:**

```json
{
  "name": ""
}
```

> RESPONSE

**响应体:**

| 名称 | 类型 | 描述 |
| ...

**响应示例:**

```json
{
  "code": 0
}
```
````

规则：
- 只有存在对应部分时才输出该小节（空数组、`None` 一律省略）。
- 无任何请求内容时 `> REQUEST` 后留空行，仍保留该标题（与 easy-yapi 一致）。
- 表格列宽固定字符串 `------------`（12 个 `-`），不随内容变化。
- 单元格转义：`|` → `\|`，换行 → `<br>`，首尾空白 trim。
- 嵌套层级前缀：每层一个 `&ensp;&ensp;&#124;─`，深度从 0 开始。
- 是否必需：`是`/`否`（英文 `YES`/`NO`）。
- 示例 JSON：2 空格缩进。

### 3.3 文案（依 `host::locale()` 前缀选中文，否则英文）

| key | 中文 | English |
|---|---|---|
| basic | `BASIC` | `BASIC` |
| request | `REQUEST` | `REQUEST` |
| response | `RESPONSE` | `RESPONSE` |
| path | `路径` | `Path` |
| method | `方法` | `Method` |
| desc | `描述` | `Desc` |
| headers | `请求头` | `Headers` |
| pathParams | `路径参数` | `Path Params` |
| query | `查询参数` | `Query` |
| form | `表单数据` | `Form` |
| body | `请求体` | `Request Body` |
| respBody | `响应体` | `Body` |
| demo | `请求示例` | `Request Demo` |
| respDemo | `响应示例` | `Response Demo` |
| name/value/required/type | `名称`/`值`/`是否必需`/`类型` | `name`/`value`/`required`/`type` |

---

## 4. YAPI 契约

### 4.1 端点

| 用途 | 请求 |
|---|---|
| 取项目信息（含分类列表） | `GET {server}/api/project/get?token={token}` |
| 新建分类 | `POST {server}/api/interface/add_cat`，body `{desc, project_id, name, token}` |
| 保存接口 | `POST {server}/api/interface/save`，见 4.2 |

`server` 来自设置 `yapiServer`（去掉尾部 `/`）；`token` 来自 storage `yapiToken`。
两个 POST 都带 `Content-Type: application/json`。

### 4.2 `save` 请求体

固定字段：

```json
{
  "token": "...",
  "catid": "62",
  "switch_notice": true,
  "title": "创建用户",
  "path": "/api/users",
  "method": "POST",
  "status": "done",
  "type": "static",
  "tag": [],
  "api_opened": false,
  "index": 0,
  "edit_uid": 0,
  "__v": 0,
  "add_time": 1767000000,
  "up_time": 1767000000,
  "markdown": "创建用户",
  "desc": "<p>创建用户</p>",
  "query_path": { "params": [], "path": "/api/users" }
}
```

请求侧：

| 字段 | 条件 | 内容 |
|---|---|---|
| `req_headers` | 总有 | `[{name,value,desc,example,required}]`，`required` 是 0/1；有 body 时包含 `Content-Type` |
| `req_query` | GET 或显式 query | `[{name,value,example,desc,required}]` |
| `req_params` | 路径里有 `{}` | `[{name,example,desc}]` |
| `req_body_type` | 有 body | `json` / `form` |
| `req_body_form` | form | `[{name,example,type,required,desc}]`，`type` 为 `text`/`file` |
| `req_body_is_json_schema` | 有 json body | `true` |
| `req_body_other` | 有 json body | JSON Schema 文本 |

响应侧：

| 字段 | 内容 |
|---|---|
| `res_body_type` | 固定 `json` |
| `res_body_is_json_schema` | `true` |
| `res_body` | JSON Schema 文本；无响应体时 `""` |

### 4.3 JSON Schema 形态

```json
{
  "$schema": "http://json-schema.org/draft-04/schema#",
  "type": "object",
  "properties": {
    "name": { "type": "string", "description": "用户名" },
    "status": { "type": "string", "enum": ["active", "inactive"] },
    "items": { "type": "array", "items": { "type": "object", "properties": {} } }
  },
  "required": ["name"]
}
```

- `int`/`long` → `"integer"`，`number` → `"number"`，`map` → `"object"`（无 properties）。
- `enum` 只对枚举类型输出。
- `required` 只在非空时输出。

### 4.4 分类（cat）

1. 名字 = Controller 简单类名；`desc` = `controller_desc`（`@Api` tags/value > 类 Javadoc 首行 > 类名）。
2. 每次导出的第一个接口前，用 `project/get` 的 `data.cat` 建映射 `name → _id`；缺失则 `add_cat` 并把返回值写入映射（同一进程内缓存）。
3. `project_id` = `project/get` 的 `data._id`。

### 4.5 成功判定

- HTTP 状态 ≠ 200 → 失败，原因 `HTTP {status}`。
- 响应不是 JSON → 失败，原因 `返回不是 JSON`。
- `errcode == 0` 或 `code == 0` 或 `message` 属于 `{"成功", "成功！"}` → 成功。
- 否则失败，原因取 `errmsg` > `message` > `未知错误`。

### 4.6 幂等

不发送 `id`：由 YAPI 按 `path + method` 覆盖（等价 easy-yapi 的 `ALWAYS_UPDATE`）。同一接口改标题不会产生新记录。

---

## 5. 命令与设置

### 5.1 命令

| id | 标题 | 前置 | 行为 |
|---|---|---|---|
| `export-selected` | 选择接口导出… | 编辑器里有 `.java` 文件 | 分析当前文件 → 接口存进插件实例 → `host::reveal_view("picker")` 打开右侧面板；面板勾选后由 `ViewEvent::Message` 回传 `{action:"export",target,picked}` 再导出 |
| `export-markdown` | 导出当前 Controller 为 Markdown | 编辑器里有 `.java` 文件 | 解析当前文件 → 输入框预填 `docs/<名>.md` → 写盘 → 打开 |
| `export-markdown-all` | 导出全部 Controller 为 Markdown | 打开项目 | 遍历项目 → 每个 Controller 一个文件 |
| `export-yapi` | 推送当前 Controller 到 YAPI | 已配 server + token | 同 4.x |
| `export-yapi-all` | 推送全部 Controller 到 YAPI | 同上 | 同 4.x |
| `set-yapi-token` | 设置 YAPI Token | — | `host::input` → `storage::set("yapiToken")` |
| `open-url` | API Export: 打开链接 | — | 通知按钮用；只接受 http(s) URL，`host::open_url` |
| `open-file` | API Export: 打开文件 | — | 通知按钮用；把路径交给 `host::open_editor` |

### 5.2 设置项

| 页面 | key | 类型 | 默认 | 说明 |
|---|---|---|---|---|
| 常规 | `controllerAnnotations` | string | `@RestController,@Controller` | Controller 注解列表 |
| 常规 | `maxDepth` | integer | `10` | 字段展开深度上限 |
| 类型结构 | `typeShapes` | string | `""` | 自定义类型结构 JSON（多行） |
| YAPI | `yapiServer` | string | `""` | YAPI 地址，`http(s)://host[:port]` |
| YAPI | `yapiSwitchNotice` | boolean | `true` | 推送时通知项目成员 |
| Markdown | `markdownDir` | string | `docs` | Markdown 输出目录（项目相对路径） |
| Markdown | `markdownOpenAfterExport` | boolean | `true` | 导出后打开文件（Markdown / OpenAPI / Postman） |
| 导出 | `panelOpenAfterExport` | boolean | `false` | 面板导出后打开最后写入的文件 |

Token 不在设置里（避免明文进 IDE 设置文件），存在插件 storage `yapiToken`；
YAPI 页的「设置 YAPI Token」按钮和选择面板底部的输入框都写同一个 key。
设置页拆分为常规 / 导出 / 右键菜单 / 类型结构 / YAPI / Markdown 六页。

### 5.2.1 选择面板（`[[contributes.views]]` id = `picker`）

- body 是 `Body::Html`，在 IDE 的沙箱 iframe 里渲染。顶部筛选、复选列表、五个导出按钮、
  Token 输入框都在这一页里；勾选状态只存在 JS 里，筛选不会丢选择。
- 筛选框右侧的按钮在「全选 / 全不选」间切换，只作用于当前筛选结果；被筛选隐藏的勾选保持不变。
- 手动勾选/取消后按钮文案立即同步，避免按钮显示「全不选」但实际会执行全选。
- 页面 → 插件：`openidea.postMessage(JSON)`，两种消息
  - `{action:"export", target:"markdown"|"yapi"|"openapi-json"|"openapi-yaml"|"postman", picked:[扁平下标]}`
  - `{action:"token", value:"…"}`
- 插件 → 页面：`host::post_view_message(view, {"message":"…"})`，页面显示在状态行。
- 扁平下标按「分组顺序 × 组内声明顺序」从 0 递增；`picked` 里的下标不存在时忽略。
- 接口名优先用 `ApiDoc.name`，为空时退化成 `<METHOD> <path>`。
- OpenAPI / Postman 只导出勾选的接口，按 Controller 分别写
  `openapiDir/<stem>.json|yaml`、`postmanDir/<stem>.postman_collection.json`；
  `<stem>` 与单 Controller 导出一致（`markdown::file_stem`）。
- OpenAPI / Postman 使用与 Tools 命令相同的服务器地址推断（`serverBaseUrl` 留空时
  `http://localhost:<server.port>`）；面板导出后是否打开最后写入的文件由
  `panelOpenAfterExport` 控制（默认关）。

### 5.2.2 右键菜单

「右键菜单」页有 18 个 boolean，控制编辑器右键 `API Export` 子菜单显示哪些命令。
插件启动（`on-startup-finished`）和设置页 Apply（`settings-changed`）后，用
`host::set_context` 写成 `plugin.yangyu.api-export.menu-*`；`plugin.toml` 的
`editor.context` 条目用 `when` 引用这些键。

| key | 默认 | 命令 |
|---|---|---|
| `menuExportSelected` | true | 选择接口导出… |
| `menuCurrentMarkdown` | true | 导出当前接口为 Markdown |
| `menuCurrentYapi` | true | 推送当前接口到 YAPI |
| `menuCurrentOpenapiJson` | true | 导出当前接口为 OpenAPI JSON |
| `menuCurrentOpenapiYaml` | true | 导出当前接口为 OpenAPI YAML |
| `menuCurrentPostman` | true | 导出当前接口为 Postman Collection |
| `menuCopyCurrentOpenapi` | false | 复制当前接口 OpenAPI JSON |
| `menuCopyCurrentOpenapiYaml` | false | 复制当前接口 OpenAPI YAML |
| `menuCopyCurrentPostman` | false | 复制当前接口 Postman Collection |
| `menuCopyPath` | true | 复制接口路径 |
| `menuCopyUrl` | true | 复制完整 URL |
| `menuCopyCurl` | true | 复制 cURL |
| `menuGenerateHttp` | true | 生成当前接口 .http 文件 |
| `menuControllerMarkdown` | false | 导出当前 Controller 为 Markdown |
| `menuControllerYapi` | false | 推送当前 Controller 到 YAPI |
| `menuOpenapiJson` | false | 导出当前 Controller 为 OpenAPI JSON |
| `menuOpenapiYaml` | false | 导出当前 Controller 为 OpenAPI YAML |
| `menuPostman` | false | 导出当前 Controller 为 Postman Collection |

默认开启的条目在插件尚未激活时也显示（`when` 写成 `!= false`）；默认关闭的条目
写成 `== true`。只剩一条可见时 IDE 会把子菜单拍平成普通条目；全部关闭时子菜单消失。
启动时读到的是全局层；项目级覆盖在该窗口 Apply 后通过 `settings-changed` 生效。
所有 `editor.context` 的 `when` 还要求 `editorLangId == 'java'`，非 Java 文件不显示子菜单。

### 5.3 错误文案

| 场景 | 文案 |
|---|---|
| 当前文件不是 Java | `当前文件不是 Java 源文件，请先打开一个 Controller。` |
| 不是 Controller | `没有在该类上找到 @RestController/@Controller，未发现可导出的接口。` |
| 没有接口 | `未找到可导出的接口。` |
| 未配 server | `未配置 YAPI 服务器地址：Settings › Plugins › API Export。` |
| 未配 token | 不报错：推送前 `host::input` 当场要一个，回车写入 `storage`，取消则整次导出中止 |
| 网络被拒 | `没有访问 {host} 的权限：请在 Settings › Plugins › API Export 里确认服务器地址并 Apply。` |
| 写文件被拒 | `无法写入 {path}（文件可能已打开且有未保存修改），请保存后重试。` |
| 成功（单文件） | `已导出到：{path}` |
| 成功（全项目） | `共 {n} 个 Controller、{m} 个接口，写入 {files} 个文件。` |
| 部分失败 | `{ok} 个成功，{fail} 个失败；详情见 Output › API Export。` |

---

### 5.4 导出与右键（0.8.0）

- 设置页新增「导出」：`serverBaseUrl`、`contextPath`、`apiTitle`、`apiVersion`、`openapiDir`、`postmanDir`、`httpDir`。
- `serverBaseUrl` 留空时：host 固定为 `localhost`，端口从当前 Controller 所属模块的 `src/main/resources/application.{properties,yml,yaml}` 读 `server.port`（找不到用 8080）；手动配置优先。
- OpenAPI 3 JSON / YAML：当前 Controller 写 `openapiDir/<Controller>.json|yaml`，全部 Controller 写 `openapiDir/openapi.json|yaml`。
- Postman Collection v2.1：当前 Controller 写 `postmanDir/<Controller>.postman_collection.json`，全部写 `postmanDir/collection.json`。
- 编辑器右键 `API Export` 子菜单默认显示：
  - 选择接口导出…
  - 导出当前接口为 Markdown
  - 推送当前接口到 YAPI
  - 导出当前接口为 OpenAPI JSON / OpenAPI YAML / Postman Collection
  - 复制接口路径 / 复制完整 URL / 复制 cURL
  - 生成当前接口 .http 文件
- 单接口 OpenAPI/Postman 写 `openapiDir/<Controller>-<方法>.json|yaml`、
  `postmanDir/<Controller>-<方法>.postman_collection.json`；一个方法有多个路径/动词时写同一个文件。
- 复制 OpenAPI JSON / YAML / Postman Collection 默认关闭，可在设置页「右键菜单」里打开。
- 另外 5 条 Controller 级命令（Markdown / YAPI / OpenAPI JSON / OpenAPI YAML / Postman）
  也可在设置页「右键菜单」里打开；改完 Apply 立即生效。
- 所有右键菜单只在 Java 文件显示（`editorLangId == 'java'`）。
- 方法级命令用光标行匹配 `ApiDoc.source_file / source_line / source_line_end`；相邻方法行区间
  在边界重叠时取结束行最早的，光标不在方法上时提示，不静默导出。
- `panelOpenAfterExport` 控制选择面板导出后是否打开最后写入的文件（默认关）。
- 右键菜单和命令不再使用命令级 `when = "editorFocus"`，避免菜单打开后焦点离开编辑器导致整条命令置灰。
- 方法级命令需要 `editor.read` capability（读光标位置）；复制功能需要 `clipboard`；完整 URL/cURL/.http 需要服务器地址（留空时自动推断）。

## 6. 明确不支持

- Kotlin / Groovy 源码
- JAX-RS、Feign、Dubbo、gRPC、Actuator、Spring WebFlux 专属注解（`Mono`/`Flux` 仅做拆包）
- `.easy.api.config`、`easy.api.yml`、Groovy 规则脚本
- HttpClient 直接发送（只复制 cURL / 生成 .http 文件）
- `@RequestMapping(params=...)` 的约束语义（`params` 只当必填 query）
- `@JsonNaming` / `@JsonView` / `@JsonUnwrapped`
- 类型推断（`var`、链式调用）
