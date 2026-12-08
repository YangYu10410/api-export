# API Export for OpenIDEA — 实施方案

> 本文是跨机器接续开发的入口：不依赖任何会话上下文，只看本文 + `SPEC.md` 就能继续。
>
> 0.6.0 解析准确率方案与执行计划见 [`specs/0.6.0-parsing-accuracy.md`](specs/0.6.0-parsing-accuracy.md)。

## 0. 当前状态（2026-12）

- **已验证：编译、测试、wasm 打包全部通过。** 环境 rustc/cargo 1.100.1；SDK `openidea-plugin` tag `v0.1.57`（`ceb02085`）。
- `cargo check --all-targets` 0 warning；`cargo test` **192 passed / 0 failed / 0 ignored**；
  `cargo build --release --target wasm32-wasip2` 产出 `dist/plugin.wasm`（769,944 字节，组件头 `0d 00 01 00`）。
- 0.9.2：右键菜单补上「复制当前接口 OpenAPI YAML」。
- 0.9.1：右键菜单新增单接口 OpenAPI/Postman 导出与复制；面板可配置导出后打开文件；菜单只在 Java 文件显示；修复相邻方法行区间重叠导致光标命中两个方法。
- 0.9.0：选择面板新增 OpenAPI JSON/YAML 与 Postman（只导勾选接口，按 Controller 分文件）；编辑器右键菜单可在设置页「右键菜单」里开关，Apply 即时生效。
- 0.8.0：OpenAPI 3 JSON/YAML、Postman Collection v2.1、右键方法级 Markdown/YAPI、复制路径/URL/cURL、生成 `.http`；服务器地址留空时按项目 `application.*` 的 `server.port` 推断。
- 0.8.2：修复泛型实参按书写作用域解析，避免包装类同包同名类劫持；完整名不再回退简单名；Markdown 文件名去掉末尾句末标点。
- 0.8.1：插件 id 改为 `yangyu.api-export`，发布签名包上架 OpenIDEA 社区市场（无功能改动）。
- 0.7.1：支持自定义组合注解（同文件/跨文件）、使用处参数覆盖、指向 `@RequestMapping` 的 `@AliasFor`。
- 0.7.0：支持接口/父类方法映射继承；无注解 override 继承祖先映射，自身映射优先，多接口同名映射记 warning。
- 0.6.0：支持 `static final String` 路径常量（同文件/跨文件/接口/`+` 拼接）、类/方法动词去重并集、Spring PathPattern 常见路径合并；解析失败记 warning 并跳过。
- 0.4.1：第三方分页容器改为约定形态（Spring Data `Page` / `Slice`、MyBatis-Plus `IPage` / `Page`）；新增「类型结构」`typeShapes` 配置，可补外部/父类/请求参数的字段；修复 YAPI 分类列表为空导致重复创建同名分类；设置页拆分为常规 / 类型结构 / YAPI / Markdown。
- **已验证**：装进 OpenIDEA，实测右键命令、OpenAPI/Postman、复制路径/URL/cURL、`.http` 和服务器端口推断。
- **未验证**：与 IDEA + easy-yapi 的逐项输出对比、200 文件解析基准、0.9.0/0.9.1/0.9.2 面板与右键菜单配置的 IDE 实装。

### 首次编译实际遇到的问题（已修，留档）

| # | 位置 | 问题 | 处理 |
|---|---|---|---|
| 1 | `src/java/index.rs:123` | `annotation_in_chain` 省略生命周期，返回值生命周期与 `class` 参数不一致（E0106） | 显式 `<'a>(&'a self, class: &'a ClassInfo) -> Option<&'a Annotation>` |
| 2 | `src/spring.rs` 的测试 | `Spring::new(&index, &SpringOptions::default())` 临时值在语句结束即释放（E0716），共 3 处 | 先 `let options = SpringOptions::default();` |
| 3 | `src/config.rs` `project_path` | Windows 下把 `/docs/a.md` 当绝对路径，拼出没有盘符、`write_file` 写不进去的路径 | 只有带盘符、或根目录本身是 POSIX 路径时才按绝对路径处理 |
| 4 | `src/java/parser.rs:121,314` | 顶层与成员循环开头的 `sc.skip()` 把 Javadoc 吃掉了，`collect_pre` 永远读不到文档注释 → 所有接口名/字段描述为空 | 改用 `sc.clone()` 做"只看不吃"的探测，位置留给 `collect_pre` |

另修了 4 个不会挂测试、但真实项目会撞到的问题：无名 `@RequestBody List<T>` 渲染出空名字表行、
JSON Schema 数组元素丢枚举值、同一文件多个 Controller 时只导出第一个、全项目导出进度条到不了 100%。

### 原「首次 cargo check 风险点」的核对结论（已逐条看 SDK 源码）

| 原怀疑 | 结论 |
|---|---|
| SDK git tag 拉不到 | `v0.1.57` 存在且可拉取 |
| `Project` / `host` / `Task` 签名出入 | 全部匹配 |
| `host::setting` 不存在 | **存在**：`setting` / `setting_bool` / `setting_string` / `setting_number` |
| `HttpRequest` 构造器 / `timeout_ms` | 匹配，`timeout_ms: Option<u32>`、`post(url, impl Into<Vec<u8>>)` |
| `host::locale()` 返回值 | `-> String` |
| `Error` 变体负载类型 | `Denied/NotFound/Invalid/Failed` 全部 `String` 负载 |
| 借用 / 生命周期 | 确实在这里，见上表 #1 #2 |

### IDE 侧的硬限制（装进 IDE 之后才暴露）

第一次在真实项目里点「推送当前 Controller 到 YAPI」，插件当场被 IDE kill：

> plugin "local.easy-yapi" exceeded its CPU budget (5000000000 fuel per call)
> Plugin "Easy YAPI (OpenIDEA)" crashed … It restarts the next time it is needed.

官方文档（`plugins/README.md` › _Sandbox and limits_）写得很清楚：

- **CPU**：每次调用 5·10⁹ wasm fuel；**一旦这次调用打开了 `tasks` 进度句柄，fuel 就按 60 s 的后台
  预算等比放大，并在每次 `task.report` 续期**；
- **时间**：命令 5 s，打开任务后 60 s；
- **内存**：256 MiB 线性内存；
- 连续崩 3 次，插件在本会话内被标记 _Failed_，要手动 toggle 或 Reload 才会再启动。

原实现把「扫全项目 + 读文件 + 解析建索引」放在 `begin_task` **之前**，于是这段全程跑在
5 s / 5e9 fuel 的裸预算里——项目一大必然超限。

已合入的修法：

1. `begin_task` 提到 `analyze` 之前，`&Task` 一路传下去（`export_markdown` / `push_yapi` 各开一次）；
2. 读取阶段每 32 个文件、展开字段树阶段每 16 个 Controller 调一次 `task.report`——
   既驱动进度条，也给本次调用续 fuel；
3. 最初加 `INDEX_BUDGET_BYTES = 16 MiB` 硬上限；后来全项目预算调到 64 MiB
   （当前值见 `src/lib.rs`），超出即截断，并在 Output 与通知里写明，
   宁可少索引（未覆盖类型退化成 `object`）也不让整次调用被 kill；
4. `push_yapi` 的 server / token 校验提到索引之前，缺配置时立刻失败，不白扫一遍项目。

> 教训：这个 IDE 的"一次调用"预算很紧。任何可能跑几秒以上的工作都必须先 `begin_task`，
> 并在循环里定期 `report`，否则用户看到的就是"插件崩了"。

### 类型解析：同名类误判（真实项目发现）

在 `smart-data-digital-admin-web` 上，`Page<ModelResp>` 被解析成了项目内的
`com.lidig.smartcommunity.admin.web.dto.request.Page`（非泛型，字段是 `List<V3DeviceListRep>`），
于是响应体整段变成了设备列表的字段，而真实的 `ModelResp` 一个都没出现。

原因链：

1. 控制器显式写了 `import org.springframework.data.domain.Page;`，但该类不在项目源码里，
   旧 `TypeIndex::find` 匹配到 import 名字后 `by_fqn` 未命中，就继续往下走了；
2. 通配 import（`import com.lidig...dto.request.*;`）**完全没有参与解析**；
3. 最后的「简单名取第一个」兜底把项目里那个 `Page` 拿了回来。

修法：

- `TypeIndex::resolve` 返回四态 `Hit::{Exact, Fallback, External, Missing}`，按 Java 顺序解析
  （完整名 → 显式 import → 同包 → 通配 import → 简单名）；
- 显式 import 指向项目外即 `External`，**不再兜底**；`Fallback` 在存在多个同名候选时也不采用；
- 外部 `Page<T>` 这类第三方分页容器退化成分页元素的数组。

验证：`cargo run --example dump -- <源码根> ModelController.java`，在 2911 个 `.java` 上
`/model/page` 的响应体已变成 `ModelResp` 的真实字段（`id: long`、`name`、`totalCount`…）。

### 0.2.0：改名 + 选择导出 + Token 入口

1. **改名**：`id` `local.easy-yapi` → `local.api-export`，显示名 `API Export`，
   crate 名 `openidea-easy-yapi` → `api-export`（wasm 产物变成 `api_export.wasm`），
   命令前缀、Output 通道、通知标题一并改。
   ⚠️ 换 id 等于换插件：旧版本要手动卸载，`storage` 里的 Token 也读不到，需要重设一次。
2. **选择导出**（`export-selected`，`Ctrl+Alt+E`）：`host::pick_many` 列出当前文件的接口多选，
   再选目标（现在面板直接提供 Markdown / YAPI / OpenAPI JSON / OpenAPI YAML / Postman 按钮）。过滤逻辑抽成纯函数 `filter_groups`，有单测。
3. **Token 入口**：设置页改成 `[[contributes.settings.pages]]` + `pages.actions`，
   挂一个「设置 YAPI Token」按钮；Token 仍存插件 `storage`，不落设置文件。
   推送到 YAPI 时若还没 Token，就地 `host::input` 要一个并保存，不用先跑去设置页。

## 1. 背景与目标

现状：用户在 IntelliJ IDEA 里用 [easy-yapi](https://github.com/tangcent/easy-yapi) 2.8.3，把 Spring Controller 导出成 Markdown、推送到 YAPI。
变更：改用 [OpenIDEA](https://github.com/l0ng-ai/openidea)（原生 Rust IDE），其插件生态是沙箱化的 **WASM 组件**，没有等价插件。

目标：自研一个 OpenIDEA 插件，覆盖 easy-yapi 的日常用法（Markdown 导出 + YAPI 推送），达到"日常够用"，不追求规则引擎兼容。

非目标：作为 easy-yapi 的替代品发布、兼容 `.easy.api.config`、支持多语言/多框架。

## 2. 已确认的技术事实

| 事实 | 结论 / 出处 |
|---|---|
| 插件形态 | 目录 + `plugin.toml` + `dist/plugin.wasm`；wasmtime + component model，`wasm32-wasip2` |
| 语言 | Rust，SDK 为 `openidea-plugin`（git 依赖，tag = IDE/CLI 版本号） |
| 命令 | `Plugin::run_command(id, ctx, arg) -> Result<Option<String>, Error>` |
| 项目读写 | `Project::read_file` / `write_file` / `find_files` / `root`；`write_file` 自动建目录、原子写、≤16 MiB、拒绝有未保存改动的目标文件 |
| 网络 | 只能 `host::fetch`（无 socket）；`HttpRequest{ method,url,headers,body,timeout_ms }`，响应 ≤8 MiB，默认 30s |
| 网络授权 | `net:<host>`(HTTPS) / `net.http:<host>`(明文) / `net:ask` / **`net:setting:<key>` / `net.http:setting:<key>`（API 1.18，按设置项里的 host 授权）** |
| 密钥 | `{{secret:name}}` 只在 **header** 里替换，插件读不到明文 → **不适合 YAPI 的 token 参数** |
| 存储 | `storage::{get,set,delete}`，64 MiB，跨重启存活 |
| UI | `host::{notify,log,input,pick,confirm,begin_task,open_editor,output_append}` |
| Java 解析 | **没有 PSI/类型系统**，必须自己解析源码文本并自建类型索引 |
| 测试 | SDK 自带 `mock::MockHost`，`cargo test` 在宿主机跑（不需要 wasm） |

## 3. 架构

```
.java 文件 ──find_files + read_file──► java::parser ──► TypeIndex
                                                        │
                        spring::collect_docs ───────────┤（注解 → ApiDoc）
                                                        │
                                    resolve + schema ───┤（泛型/继承/深度 → 字段树）
                                                        │
                        ┌───────────────────────────────┴──────────────┐
                        ▼                                              ▼
                markdown::render                              yapi::push
                        │                                              │
        Project::write_file + open_editor                    host::fetch(JSON)
```

关键取舍：

1. **不引入 tree-sitter**（C 代码，wasm 构建链复杂）。自己写扫描器 + 递归下降，只解析需要的子集；解析失败的文件记日志跳过，不中断整体导出。
2. **Transport 抽象**：`yapi` 模块只依赖 `Transport` trait（自有的 `Request`/`Response`），`lib.rs` 里用 `host::fetch` 实现。这样子逻辑全部可在宿主机单测，不需要 wasm 或 MockHost。
3. **纯函数优先**：解析、映射、渲染、请求体构造都不碰 host，`lib.rs` 只做胶水。

## 4. 模块职责

| 文件 | 职责 | 不做什么 |
|---|---|---|
| `src/lib.rs` | `impl Plugin`、命令路由、收集文件、写盘、发请求、提示 | 不解析、不渲染 |
| `src/config.rs` | 读设置与 storage，给默认值 | 不做校验逻辑 |
| `src/model.rs` | `ApiDoc`/`Field`/`Param`/`Kind`/`HttpMethod` + Java AST（`TypeRef`/`Annotation`/`Javadoc`） | 不含逻辑 |
| `src/labels.rs` | 依 `host::locale()` 选中文/英文文案 | 不包含业务 |
| `src/java/scanner.rs` | 字符级扫描：跳过 trivia、读标识符/字符串/数字、括号匹配、Javadoc 解析 | 不理解语义 |
| `src/java/parser.rs` | 编译单元 → `Unit{package, imports, classes}`：类/嵌套类/record/enum/字段/方法/注解/泛型 | 不做类型解析 |
| `src/java/index.rs` | 全项目索引：FQN、简单名、import、父类链；`find(TypeRef)` | 不展开字段 |
| `src/spring.rs` | Controller 判定、路径合并、方法推断、参数分类、必填/默认值 | 不构造字段树 |
| `src/resolve.rs` | 泛型替换、继承合并、循环/深度截断 → `Field` 树 | 不渲染 |
| `src/schema.rs` | 字段树 → 表格行 / demo JSON / JSON Schema | 不管 markdown 排版 |
| `src/markdown.rs` | `ApiDoc` → Markdown 文本 | 不写文件 |
| `src/yapi.rs` | `Transport` trait、`Client`（project/get → cat → save）、请求体构造、错误判定 | 不发通知 |

## 5. 里程碑

### M0 — 环境（需要在有 Rust 的机器上）
- [x] `rustc --version` ≥ 1.85；`rustup target add wasm32-wasip2`（实测 1.100.1，target 已装）
- [x] 确认 OpenIDEA 版本 → 改 `Cargo.toml` 里的 SDK `tag`
- [x] `cargo check` 通过（首个里程碑的**唯一**硬门槛）

### M1 — 骨架可装
- [x] `cargo build --release --target wasm32-wasip2` 产出 wasm（`dist/plugin.wasm`，759,994 字节）
- [x] `plugin.toml` / `settings/*.schema.json` 通过 IDE 的安装校验（`Install Plugin from Disk…` 或 `openidea-plugin check`）
- [x] 右键菜单与关键命令在 IDE 里可见、可执行

### M2 — Java 解析
- [x] `tests/java_parse.rs` 覆盖：嵌套泛型、record、enum、内部类、数组/可变参数、多行注解、Javadoc
- [ ] 200 个文件解析 < 1s（本机基准，记录在 PR/commit 里）

### M3 — Spring 映射
- [x] `tests/spring_map.rs`：类级+方法级路径、多路径交叉、方法推断、参数六分类、必填/默认值、multipart

### M4 — 模型与 Markdown
- [x] `tests/markdown_golden.rs`：输出与 `tests/fixtures/expected/*.md` 逐字节一致（CRLF 归一后）
- [x] 泛型/继承/循环/深度、demo 值、表格缩进与转义

### M5 — YAPI
- [x] `tests/yapi_flow.rs`：脚本化 Transport 断言 project/get → add_cat → save 的 URL 与 body
- [ ] 失败路径：非 200、非 JSON、`errcode != 0`、缺 token、缺 server（前三项已覆盖，后两项在 `lib.rs` 里无自动化测试）
- [x] cat 查找命中后不再 `add_cat`（同一进程内缓存）

### M6 — 打磨
- [x] 任务进度、Output 通道、中文错误文案（已随 0.8.0 实装验证）
- [x] README 与本文更新为"已验证"状态
- [x] 在真实 Spring 项目手测导出命令（Markdown / YAPI / OpenAPI / Postman / 复制 / `.http`）
- [ ] 与 IDEA + easy-yapi 的输出做逐项对比

## 6. 验收标准

1. 对真实 Controller 执行导出 → `docs/<名>.md` 结构、字段描述、必填标记、示例值正确。
2. 全项目导出 → 汇总"共 N 个 Controller / M 个接口 / K 个失败"。
3. YAPI 推送 → 分类按类名创建、接口可打开、重复推送不产生重复。
4. `cargo test` 全绿（不跳过）。
5. IDE 日志无 panic，导出过程中可取消。

## 7. 风险与对策

| 风险 | 影响 | 对策 |
|---|---|---|
| 没有 PSI/类型推断 | 复杂写法识别不出 | 只依赖声明类型；失败文件跳过并记日志；README 列限制 |
| 手写解析器 bug | 漏接口或字段 | fixture 驱动；真实项目回归；解析异常不中断整体 |
| 同名类 | 解析到错误 DTO | 泛型实参保留书写作用域；完整名不回退；歧义不猜 |
| `write_file` 被拒（目标有未保存改动） | 该文件失败 | 捕获 `Invalid`，提示"请先保存"，继续下一个 |
| 网络授权未给 | 推送失败 | 统一提示去 Settings Apply，并暴露 `open_setting` 入口 |
| SDK tag 不匹配 | 编译/加载失败 | `git ls-remote --tags` 对照版本 |
| wasm 体积 | 加载变慢 | release profile: `opt-level="s"` + lto + strip |

## 8. 与 easy-yapi 的差异（有意为之）

| 维度 | easy-yapi 2.8.3 | 本插件 |
|---|---|---|
| 规则配置 | `.easy.api.config` + Groovy 脚本 | 仅设置项；不读配置文件 |
| 通道 | Yapi / Postman / Markdown / cURL / HttpClient | Markdown / YAPI / OpenAPI / Postman / cURL / `.http` |
| 框架 | Spring / JAX-RS / Feign / Actuator / gRPC | 仅 Spring MVC |
| 语言 | Java / Kotlin | 仅 Java |
| 幂等 | 4 种模式 + 字段 diff | 交给 YAPI 的 path+method 去重 |
| 导出位置 | 另存为对话框 / 剪贴板 | 直接写项目文件（默认 `docs/`），可改路径 |

## 9. 交付物

- 可编译的 Rust crate（`cdylib` + `rlib`）
- `plugin.toml` / `settings/*.schema.json` / `icon.svg`
- `docs/PLAN.md`（本文）、`docs/SPEC.md`（行为契约）
- 测试与 fixture
- 一份"已验证/未验证"清单
