# API Export for OpenIDEA

把 Spring MVC 的 Controller 导出成 Markdown、OpenAPI、Postman，推送到 [YAPI](https://github.com/YMFE/yapi) 的 [OpenIDEA](https://github.com/l0ng-ai/openidea) 插件。

它参照 IntelliJ 插件 [easy-yapi](https://github.com/tangcent/easy-yapi) 的日常用法重写，但**不移植**它的规则引擎（`.easy.api.config` / Groovy 脚本）：采用「约定优先 + 少量设置项」，标准 Spring 注解开箱即用。

---

## ✅ 当前状态

**已验证：`cargo check` / `cargo test` / wasm 打包 / IDE 实装全部通过。**

| 验证项 | 结果 |
|---|---|
| `rustc` / `cargo` | 1.100.1（`edition = "2024"`，`wasm32-wasip2` 已安装） |
| SDK 依赖 | `openidea-plugin` tag `v0.1.57`（`ceb02085`）可拉取、可编译 |
| `cargo check --all-targets` | 通过，0 warning |
| `cargo test` | 192 个测试通过，0 失败，0 忽略 |
| `cargo build --release --target wasm32-wasip2` | 通过，`dist/plugin.wasm` = 769,944 字节（0.9.2 本地测试包，未上架） |
| 装进 OpenIDEA 实测 | 已验证：右键命令、OpenAPI、Postman、复制、`.http`、服务器端口推断（0.9.0/0.9.1/0.9.2 面板与右键菜单配置待手测） |

0.6.0 起支持 `static final String` 路径常量（同文件/跨文件/接口/`+` 拼接）、类级与方法级动词并集、`/**` 和 `{*path}` 的常见路径合并；解析失败会记 warning 并跳过该接口。0.7.0 起支持接口/父类方法映射继承：无注解 override 继承祖先映射，自身映射优先，多接口同名映射记 warning。0.7.1 起支持自定义组合注解（同文件/跨文件）、使用处参数覆盖，以及指向 `@RequestMapping` 的 `@AliasFor`。0.8.0 起支持 OpenAPI 3 JSON/YAML、Postman Collection、右键方法级 Markdown/YAPI、复制路径/URL/cURL 和生成 `.http`。0.8.1 起插件 id 改为 `yangyu.api-export`，发布签名包上架 OpenIDEA 社区市场（无功能改动）。0.8.2 起修复泛型实参跨作用域解析，并去掉 Markdown 文件名末尾句末标点。0.9.0 起选择面板可直接导出 OpenAPI JSON/YAML 与 Postman（只导勾选接口），编辑器右键菜单可在设置页「右键菜单」里开关。0.9.1 起右键菜单新增单接口 OpenAPI/Postman 导出与复制，面板可配置导出后打开文件，菜单只在 Java 文件显示。0.9.2 补上「复制当前接口 OpenAPI YAML」。

首次编译的真实问题只有 4 处（生命周期标注、临时值借用、路径拼接、Javadoc 被跳过），与最初预判的
"SDK 签名对不上"无关：`Project` / `host` / `Task` / `HttpRequest` / `Error` 的用法与 v0.1.57 完全一致。
剩余风险集中在 IDE 侧手测（`plugin.toml` 校验、capability 授权、命令入口是否出现）。

---

## 从零跑通

前置：Rust ≥ 1.85（`edition = "2024"`）、能访问 GitHub 与 crates.io。

`rust-toolchain.toml` 已经把 `stable` 与 `wasm32-wasip2` 钉住，第一次 `cargo` 会自动装 target；
如果机器不允许联网下载，删掉该文件后手动执行 `rustup target add wasm32-wasip2`。

```bash
# 1. 纯逻辑验证（不产出 wasm，最快的反馈回路）
cargo check
cargo test

# 2. 构建插件（产物名是 crate 名 + .wasm）
cargo build --release --target wasm32-wasip2
# Windows:
copy target\wasm32-wasip2\release\api_export.wasm dist\plugin.wasm
# macOS / Linux:
cp target/wasm32-wasip2/release/api_export.wasm dist/plugin.wasm

# 3. 安装（二选一）
#    方式 A：打包成 .oiplugin 再装（推荐，最小）
#      dist/<id>-<版本>.oiplugin 由打包步骤生成（id 现在是 yangyu.api-export）；
#      IDE 里 Settings › Plugins › Install Plugin from Package File… 选它。
#      未签名包会提示一次警告，正常继续即可。
#    —— 上架 OpenIDEA 社区市场后，也可在 Settings › Plugins › Available 搜 "API Export" 安装。
#    方式 B：目录式，改完直接 Reload（开发时用）
#      openidea-plugin link .        # 把本目录登记为 linked 插件
#      之后改代码 → openidea-plugin build 或 cargo build → Settings › Plugins › Reload
#      ⚠️ 不要把本目录直接用于「Install Plugin from Disk…」：它会把 target/（通常数 GB）
#         一起复制到插件目录。要装目录，请只指向 dist/package/ 这个小目录。
```

**第一步永远是 `cargo check`。** 首次编译要拉 SDK 源码 + crates，耗时几分钟；
已经踩过的坑记在 `docs/PLAN.md` 的「首次编译实际遇到的问题」。

## 版本对齐

`Cargo.toml` 里的 SDK 依赖写成：

```toml
openidea-plugin = { git = "https://github.com/l0ng-ai/openidea", tag = "v0.1.57" }
```

`tag` 是 **CLI/IDE 的版本号**，不是插件 API 版本号。查可用 tag：

```bash
git ls-remote --tags https://github.com/l0ng-ai/openidea
```

选与 OpenIDEA 版本一致的（`Settings › About` 能看到，形如 `0.1.57`）；拉不到就说明 tag 写错了。`plugin.toml` 里 `engines.openidea = "^1.20"` 表示需要 API 1.20+（对应 OpenIDEA 0.1.57+）——组件链接的就是 `openidea:plugin@1.20.0`，写低了 IDE 会拒绝链接。

## 使用

| 命令（Search Everywhere 搜 `API Export`） | 入口 | 说明 |
|---|---|---|
| 选择接口导出… | 编辑器右键 `API Export` / Tools / `Ctrl+Alt+E` | 把当前文件的接口载入右侧「API Export」面板：可筛选、多选，再导出 Markdown / YAPI / OpenAPI JSON / OpenAPI YAML / Postman（只导勾选的接口） |
| 导出当前 Controller 为 Markdown | `Ctrl+Alt+M` / Tools | 默认写到 `docs/<类注释或类名>.md`，会弹输入框让你改路径 |
| 导出当前接口为 Markdown | 编辑器右键 `API Export` | 光标所在方法的接口，写到 `markdownDir/<Controller>-<接口>.md` |
| 推送当前接口到 YAPI | 编辑器右键 `API Export` | 只推送光标所在方法 |
| 导出当前接口为 OpenAPI JSON / YAML | 编辑器右键 `API Export` | 光标所在方法；写到 `openapiDir/<Controller>-<接口>.json|yaml` |
| 导出当前接口为 Postman Collection | 编辑器右键 `API Export` | 光标所在方法；写到 `postmanDir/<Controller>-<接口>.postman_collection.json` |
| 复制当前接口 OpenAPI JSON / YAML / Postman Collection | 编辑器右键 `API Export`（默认关） | 复制光标所在方法的定义到剪贴板 |
| 推送当前 Controller 到 YAPI | `Ctrl+Alt+Y` / Tools | 分类按 Controller 类名自动创建 |
| 导出全部 Controller 为 Markdown / YAPI | 项目视图右键 / Tools | 每个 Controller 一个文件 |
| 导出 OpenAPI JSON / YAML | Tools 菜单 | 当前 Controller 或全部；写到 `openapiDir` |
| 导出 Postman Collection | Tools 菜单 | 当前 Controller 或全部；写到 `postmanDir` |
| 复制接口路径 / 完整 URL / cURL | 编辑器右键 `API Export` | 光标所在方法的路径、完整 URL 或 cURL |
| 生成当前接口 .http 文件 | 编辑器右键 `API Export` | 写到 `httpDir`，OpenIDEA HTTP Client 可直接发送 |
| 设置 YAPI Token | Settings 设置页按钮 / Tools 菜单 | 存进插件私有 storage，不写进 IDE 设置文件 |

### 首次配置

设置页按功能拆成 **常规 / 导出 / 右键菜单 / 类型结构 / YAPI / Markdown** 六页。

「右键菜单」页用 18 个开关控制编辑器右键 `API Export` 子菜单里显示哪些命令：方法级的 10 条默认开启（含单接口 OpenAPI/Postman 导出），3 条复制 OpenAPI JSON/YAML/Postman 默认关闭，Controller 级的 5 条默认关闭。菜单只在 Java 文件显示。改完点 Apply 立即生效；项目级覆盖在 Apply 后按窗口生效。

`导出` 页填 `serverBaseUrl`（留空时自动用 `http://localhost:<项目 application.* 里的 server.port>`，找不到端口就用 8080）、`contextPath`（如 `/api`）、OpenAPI 标题/版本和三个输出目录；`panelOpenAfterExport` 控制面板导出后是否打开最后写入的文件（默认关）。完整 URL、cURL、`.http` 和 OpenAPI servers 都用它；只复制接口路径不需要。手动填了 `serverBaseUrl` 就完全按配置来。

1. `Settings › Plugins › API Export › YAPI` 填 **YAPI 服务器地址**（如 `http://yapi.example.com`），点 Apply。
   ⚠️ 地址填成 `http://` 时，IDE 会单独申请「允许明文 HTTP」权限；填 `https://` 则用另一条权限。这是 IDE 的安全模型，两条都已在 `plugin.toml` 里声明为可选能力。
2. 点 `YAPI` 页里的 **「设置 YAPI Token」** 按钮（或执行同名命令），粘贴项目私有 token（YAPI 项目页 › 设置 › token）。
   Token 没设置时，推送/选择导出到 YAPI 会**当场弹输入框**要一个，回车即保存，不用先跑去设置页。
3. `Ctrl+Alt+E` 会把当前文件的接口载入右侧「API Export」面板：顶部筛选、列表多选，底部除了 Markdown / YAPI，还可以把勾选的接口导出成 OpenAPI JSON / YAML 或 Postman Collection。面板里还有 Token 输入框（没配 Token 时直接在那儿填，点「保存 Token」即可）。面板是 IDE 自己的工具窗口，可以拖动/缩放。
4. 对某个 Controller 执行推送，成功后提示会给出 YAPI 链接。

### 类型结构配置

`Settings › Plugins › API Export › 类型结构` 里的 `typeShapes` 是一个多行 JSON，用来给项目外或无法解析的类型补字段：

```json
{
  "com.acme.common.PageResult": {
    "fields": [
      { "name": "pageNo", "type": "int", "desc": "页码" },
      { "name": "pageSize", "type": "int", "desc": "每页条数" },
      { "name": "total", "type": "long" },
      { "name": "records", "type": "T[]" }
    ]
  }
}
```

- `type` 支持：`string` / `int` / `long` / `number` / `boolean` / `object` / `map` / `T` / `T[]`；`T` / `T[]` 对应当前类型的第一个泛型实参。
- `object` 可以用 `children` 嵌套字段；`desc` / `required` / `enum` 可选。
- 匹配顺序：FQN 精确匹配 → 显式/通配 import 能确定的 FQN → 简单名。
- 合并规则：项目内已解析字段、第三方分页内置字段都会保留；用户配置同名字段覆盖，新字段追加。比如只给 `Page` 配 `pageNo`，`content` 和元素字段仍然保留。
- 外部自定义分页类型没有内置字段：配置里要用 `records: T[]` / `content: T[]` 指定元素字段，否则只会有你配置的字段。
- 外部父类：给 `BasePage` 配了字段后，`class MyPage extends BasePage` 会把配置字段合并进子类。
- 请求参数：外部 `PageQuery` / `Pageable` 等作为无注解 / `@ModelAttribute` / `@RequestBody` 参数时使用配置字段；`@RequestParam` 修饰的复合对象仍按单个参数处理。
- 配置非法：Output 里记 warning，回退到内置/普通解析，不会让整次导出失败。

例如给 Spring Data `Pageable` 补请求参数：

```json
{
  "org.springframework.data.domain.Pageable": {
    "fields": [
      { "name": "page", "type": "int", "desc": "页码（0 起）" },
      { "name": "size", "type": "int", "desc": "每页条数" },
      { "name": "sort", "type": "string", "desc": "排序，如 field,asc" }
    ]
  }
}
```

## 能力与权限

| 能力 | 风险 | 用途 |
|---|---|---|
| `project.read` | 低 | 读取项目里的 `.java` |
| `project.write` | **高** | 写 Markdown 文件到项目里 |
| `storage` | 低 | 保存 YAPI Token |
| `clipboard` | 低 | 复制接口路径 / URL / cURL |
| `editor.read` | 低 | 读取光标位置，确定右键命令作用于哪个接口方法 |
| `events` | 低 | 监听设置变更，Apply 后即时刷新右键菜单 |
| `net:setting:yapiServer` | 中 | 访问 HTTPS 的 YAPI |
| `net.http:setting:yapiServer` | 中 | 访问明文 HTTP 的 YAPI |

`project.write` 会被渲染成"等同于在你的机器上运行代码"级别的高风险提示——这是 IDE 的既定规则，因为插件确实会写文件。所有写入都限制在项目根目录内（绝对路径也必须在项目内），只写 Markdown / OpenAPI / Postman / `.http`。

## 已知限制

- 只解析**声明类型**，不做类型推断：`var`、链式调用推导出来的泛型、动态返回值会退化成 `object`。
- 只支持 Java 源码，不支持 Kotlin。
- 只支持 Spring MVC 注解，不支持 JAX-RS / Feign / Dubbo / gRPC / Actuator。
- 接口/父类方法映射会继承：无注解 override 继承祖先映射，自身映射优先；多个接口声明同一方法映射时取 class_chain 里第一个并记 warning。
- 无注解 override 只继承方法级映射；接口方法参数上的 `@PathVariable` / `@RequestBody` 等不会自动复制到实现方法，需要在实现方法上重新标注。
- 组合注解的 `@AliasFor` 只支持指向 `@RequestMapping` 的 `path` / `method`；指向 `@GetMapping` 等其他目标、以及深层别名链不做。
- 组合注解的元注解递归最多 3 层；检测到循环或非映射注解时忽略。
- 组合注解元素的 `default` 值不参与合并；路径/方法需要在元注解或使用处显式写出。
- 只解析项目源码里的注解声明；第三方 JAR 里的组合注解不解析。
- 路径常量只支持 `static final String` / 接口常量 / `+` 拼接；方法调用、三元表达式、非 String 常量会 warning 并跳过。
- 路径合并支持类路径 `/api/**`、`/api/*` 的前缀；根 `/**` + 方法路径、类路径 `{*var}` + 非空方法路径、`/*.html` 扩展名模式暂不支持，会 warning 并跳过。
- OpenAPI 的 schema 按接口内联到 `components.schemas`，不做跨接口去重；`consumes` / `produces` / `params` / `headers` 条件语义没有完整建模。
- Postman 不做认证推断；请求里的 token 用 `{{token}}` 占位。
- `.http` 的 multipart 只生成文本字段和文件字段提示，文件需要在 IDE 里补。
- 服务器地址推断只读当前 Controller 所在模块（或项目根）的 `src/main/resources/application.{properties,yml,yaml}`，不解析 `application-<profile>` 和远程配置；多模块端口不同或用了 profile 的项目请手动填 `serverBaseUrl`。
- 不读取 `.easy.api.config` 与 Groovy 规则脚本；需要自定义时改插件设置或提 issue。
- 右键菜单开关在插件启动时按全局设置写入；项目级覆盖要等该窗口点一次 Apply 才生效。
- 类型解析按 Java 作用域规则：完整名 → 显式 import → 同包 → 通配 import → 简单名。
  带点的完整名/嵌套类名在索引里找不到时按外部类型处理，不再退回同包/import 的同名类；
  泛型实参按**实参书写处**的作用域解析，不随包装类改变。
  显式 import 指向项目外的类（例如 Spring Data 的 `Page`）**不会再退回项目内的同名类**；
  只剩简单名且有多个同名候选时不猜，退化成 `object`。
- 第三方分页容器按约定 JSON 形态输出：
  - Spring Data `Page` / `PageImpl`：`content` + `totalElements` / `totalPages` / `number` / `size` / `numberOfElements` / `first` / `last` / `empty`
  - Spring Data `Slice`：`content` + `number` / `size` / `numberOfElements` / `first` / `last` / `hasNext` / `hasPrevious`
  - MyBatis-Plus `IPage` / `Page`：`records` + `total` / `size` / `current` / `pages`
  - `Window` 仍按 `T[]`
  这些字段名是约定形态，不是从 JAR 解析出来的；目前只输出顶层分页元数据，不展开 `pageable` / `sort`。
  `Page` 同名：按 import / 包名区分 Spring Data 与 MyBatis-Plus；没有 import 线索时按 `T[]`。
  这些内置结构可以用「类型结构」配置补充/覆盖；用户配置按字段名合并，不会丢掉 `content` / `records` 里的元素字段。
- Controller 参数是 Spring Data `Pageable` 时，内置不会输出 `page` / `size` / `sort`；可以在「类型结构」里给 `org.springframework.data.domain.Pageable` 配置字段。
- **索引预算 64 MiB**：全项目导出会扫一遍项目里所有 `.java` 自建类型索引（IDE 不提供类型系统）。
  源码总量超过 64 MiB 就截断，并在 Output 与通知里说明，被截断没覆盖到的类型退化成 `object`。
  「当前 Controller」不走全量扫描，只读依赖闭包（≤1000 文件），不受这条预算限制。
  64 MiB 是源码读取预算，不是内存上限；wasm 线性内存上限 256 MiB，极端大项目仍需实测。
- YAPI 侧按 `path + method` 幂等（与 easy-yapi 默认行为一致），不做字段级 diff。

## 目录结构

```
examples/
└── dump.rs           # 不开 IDE，直接把一个源码目录解析成 Markdown（对拍 / 排查用）
src/
├── lib.rs            # 插件入口：命令路由、任务、通知
├── config.rs         # 设置/存储
├── constant.rs       # static final String 常量解析
├── http.rs           # URL / cURL / .http
├── openapi.rs        # OpenAPI 3 JSON/YAML
├── postman.rs        # Postman Collection v2.1
├── model.rs          # 统一模型 + Java AST
├── labels.rs         # 中英文文案
├── java/             # 扫描器、Javadoc、解析器、全局索引
├── spring.rs         # 注解 → ApiDoc
├── resolve.rs        # 泛型/继承/深度/循环
├── type_shape.rs     # 第三方分页容器的约定形态
├── schema.rs         # 字段树 → 表格 / demo / JSON Schema
├── markdown.rs       # ApiDoc → Markdown
└── yapi.rs           # YAPI 客户端与请求体
tests/
├── common/mod.rs     # fixture 装载
├── fixtures/         # 自造的 Spring 样例工程 + Markdown 期望文件
├── java_parse.rs
├── spring_map.rs
├── markdown_golden.rs
├── settings_schema.rs
└── yapi_flow.rs
docs/
├── PLAN.md           # 方案与里程碑
└── SPEC.md           # 行为契约（解析规则 / 输出格式 / YAPI 接口）
settings/
├── general.schema.json
├── type-shapes.schema.json
├── yapi.schema.json
└── markdown.schema.json
```

## 不开 IDE 排查

解析结果不对时，可以跳过 IDE，直接把一个源码目录跑成 Markdown 对拍：

```bash
cargo run --example dump -- /path/to/src/main/java UserController.java
```

第一个参数是源码根目录，第二个是文件名过滤（省略则导出该目录下所有 Controller）。
它和插件走同一套解析 / 映射 / 渲染代码，只是把「读项目」换成了 `std::fs`，
所以这里看到的 Markdown 与 IDE 里导出的一致。

## 许可

Apache-2.0。实现是独立重写，行为规格参考 [tangcent/easy-yapi](https://github.com/tangcent/easy-yapi) 的公开源码与文档；未复制其代码，也未包含其资源文件。
