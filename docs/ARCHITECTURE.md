# 架构

Quiet.md 是一个单进程 GPUI 应用（Rust，约 4 万行）。一篇文档在内存里是一棵 block 树（`model.rs`），在磁盘上是一份 DocxXML 文件（`docxml.rs`）。编辑器把这棵树画成一个虚拟化列表。

仓库是一个 Cargo workspace，分三个 crate：

- **`crates/core`（`fdl_core`，约 1 万行）**：文档引擎。包括模型、DocxXML、编辑内核和撤销、磁盘上的文档库、Markdown / HTML 导入和 Markdown 导出。它不依赖 GPUI，可以单独编译和测试（`cargo test -p fdl_core`），fuzzer 也在这里。
- **`crates/ai`（`fdl_ai`）**：AI 的「核心」，夹在模型接入和写入文档之间，负责拼提示词、把模型输出整理成块。酒馆核心（`tavern`）读写 SillyTavern 的 Chat Completion 预设，照它的规则跑宏、正则，拼出 messages。`run` 是助手对话的可换核心（酒馆 / Agent 循环）：核心不做网络和读写，只吐出「发这个请求」「调这些工具」「说完了」，网络、跑工具由界面那头做。Agent 的工具（`run::tools`）只读、只看当前空间：`list_folder`（空间总览、文件夹）、`search`（跨文档找篇，或在一篇里找块带上下文；关键词可省，按文件夹、标签、时间筛）、`read_document`（用 `fdl_core::dialect` 读出带块号的正文，分页、标题结构，`SPACE.md` 读空间说明全文）、`list_tasks`（待办和行内提醒）、`backlinks`、`list_trash`、`read_file`（读一份运行时文件的原文）、`memory_search`（在 `MEMORY.md` 的每行和这个助手在这个空间里以前的对话 `Shelf::past` 里按关键词找，没有向量库，命中多的、新的在前）、`read_conversation`（往前翻这一段对话的原文 `Shelf::conversation`，每句带编号 `#n` 和时间，压缩掉的也在）；Margin 的内置说明在 `run::docs`（`run/prompt/docs/*.md` 七篇，`include_str!` 编进来，讲空间和文档、块和格式、待办提醒、助手和设定、记忆、电脑、回滚和确认）：`list_folder("margin-docs")` 列、`read_document("margin-docs/xxx.md")` 读，只读，写的工具碰到就说只读（不问用户、不记改动）；说明要和代码一致，改了功能顺手改说明；一次 run 共用一份块短号（`Shelf::refs`），哪个工具报的都一样。工具分组（`run::deferred`）：`space`（文档、文件夹、待办、最近删除）和 `files`（运行时文件）总是给全，`memory`（`memory_search`、`read_conversation`）和 `computer`（只在配了电脑时有，`Shelf::computer`）延迟加载——工具段里只列名字和一行说明、标 `[deferred: use load_tools to load full schema]`，`tools` 里先没有它的定义；模型调 `load_tools(namespace)` 由 Agent 核心自己答（不交给宿主），下一轮起给完整定义，加载过的这次 run 一直在。长对话会压缩（`run::compact`）：之前的对话估出来超过预算（假定上下文 128k token 的六成，中文一字一个、其他四个字符一个）时，Agent 的 `begin` 先交出 `Act::Compact`（总结请求，不给工具），宿主发给同一个模型、收齐文字，`Pending::done` 做成 `Summary`（替代 `Chat::history` 的前几句，还记着最后一句的时间，重问拿掉了后面的就对不上），记进对话文件（`Chat::summary`），再交回 `Core::compacted`；请求里系统提示词不变，后面单独一条总结，再接没总结的原文（从一句用户的话开始，压到预算的四分之一以下）。再超了，上一段总结和新的一截一起再总结；没总结成就这次照整段发。Agent 的系统提示词由 `run::prompt` 拼，四层顺序固定（稳定的在前，前缀吃得到缓存）：基础提示词 `run/prompt/base.md`（英文，`include_str!` 编进来，只换 `{{name}}`、`{{model}}` 两个占位符）、工具段、运行时文件（助手的名字，`SOUL.md`、`IDENTITY.md`、`USER.md`、`MEMORY.md`、`SPACE.md`，空的写 (empty)，每份太长只放开头（`MEMORY.md` 4000 字，其余 2000 字）、提示用 `read_file`）、现场（空间概况、附带的资源）；占位符只在基础提示词里换。系统提示词里不放时间：Agent 拼消息时给用户的每句话前面标上 `Shelf::stamp`（`[Sat 2026-11-28 21:24 Asia/Taipei]`，照 `Turn::at` 和宿主给的时区名、偏移，星期几在代码里算），前缀因此稳定、吃得到缓存。Agent 另有九个写工具（`run::write`，也只在当前空间，没有只读开关）：`create_document`、`insert_blocks`、`update_blocks`（按块号换掉几块）、`replace_text`（按纯文字找一处换掉，保留那里的样式）、`create_folder`、`move`、`rename`、`trash`、`restore`；`SPACE.md` 也能用前三个改。运行时文件按纯文字改（`edit_file`：整份换、换字或接在末尾），照宿主现读的原文改，经 `Host::file` / `save_file`（助手标识 `Shelf::who`）落地，记成 `changes::Op::File`，能回滚；记住一件事就是往 `MEMORY.md` 接一行，下一段对话的系统提示词里就有。难撤销的几样先问用户（`write::confirm`：`trash`，和一次删掉 `write::DROPS`（5）块以上的 `update_blocks`）：核心把一轮的调用照顺序做，碰到要问的单独交出 `Act::Confirm { call, summary }`，宿主弹确认卡，答案交回 `Core::confirmed`，同意了才照常交出 `Act::Use`，不同意（用户停了也算）就把 `write::DECLINED` 当结果，一轮都有了结果才照原顺序交回模型。还有一个创作工具 `generate_image`：给 `doc` 和位置（块号前后、开头、末尾）就把图片块插进那篇、记进改动能回滚，不给就画在对话里；`me` 时带上助手绑定的形象（图像库里的人物），画风用当前的。宿主的 `Host::picture` 先记下一张、`Host::paint` 再开始画，参数不对、文档变了这些先查完才花额度。正文用 `dialect::write` 写回、新块号接着同一份 `Refs` 发；写之前比对指纹（`run::changes::print`，序列化后不看标题），这篇在它读过之后又被改过就不写、让它先重读。真正落地由宿主实现 `write::Host`（文档库、开着的编辑器），整篇换正文走 `Core::replace_body`（一步撤销）。每轮的改动记在 `run::changes::Changes`（改前的整篇、新建、移动、改名、删除、恢复、运行时文件的原文），跟着这句回答存进对话；回滚倒着撤销，新建的移到最近删除，之后被手改过的先列出来让人确认。宿主每次备一份素材快照（`run::Shelf`：每篇的标题、所在、标签、链接和纯文字正文，文件夹，最近删除，读正文块的办法 `run::Library`——后台线程上用 `fdl_core::store::Reader` 只读地读文件、读过的留着，编辑器里开着的那篇用编辑器里的——空间的 `SPACE.md`、所用助手的名字和运行时文件（`files::Files`）、这句话附带的资源 `run::Resource`——文件夹、文档、文档里的几块——、所选模型的显示名、现在的时间和时区），两个核心看到的是同一份，怎么用由核心自己定。对话记录也在这里（`run::chat`：每句话带着当时的资源，整段记着自己选的助手、临时换的核心；旧版记的权限读进来不管）。助手的素材（写作设置和预设、图像库）放在所有空间共用的全局库 `MarginAI/` 里（`global`），连同从各空间旧位置并进来的迁移；助手本身（名字、头像、开场白、核心、模型、形象、声线；旧版的默认权限读进来不管，旧版内置助手的默认名字换成现在的、默认设定丢掉）也在那里（`assistants`）。助手的运行时文件也在全局库（`files`）：`USER.md`（用户是谁，全局一份，在 `MarginAI/` 根目录），每个助手的 `SOUL.md`（设定）、`IDENTITY.md`（性格、气质这类文字；名字、头像仍以 `assistants.json` 为准）、`MEMORY.md`，在 `MarginAI/assistants/<标识>/`；旧版存在 `assistants.json` 里的设定原样留着，等 `files::migrate` 搬进 `SOUL.md` 才去掉，还没有 `USER.md` 时拿写作设置的人设当初稿。助手自己的电脑（`computer`）是一台远程 Linux 沙箱（envd），也是 sans-IO：`computer::request` 把 `computer_exec`（`/bin/sh -c`，Connect 流式回 stdout、stderr 和退出码）、`computer_read_file`、`computer_write_file`（`/files` 上传下载）变成要发的 HTTP 请求，宿主发出去，`computer::finish` 把状态码和正文变成给模型看的文字（太长取头尾）；沙箱是常驻的一台，每段对话一个工作目录（`computer::workdir`），相对路径照它算；地址和 Key 由宿主管（不进 `fdl_ai`）。没配电脑时基础提示词里讲电脑的那一行（`prompt::COMPUTER_LINE`）去掉，工具段说电脑这次用不了。`crates/ai/tests/computer_live.rs` 在真电脑上跑一遍（默认忽略，地址和 Key 只从环境变量读）。每个空间根目录另有一份写给助手看的 `SPACE.md`（`space_md`），空间的默认助手记在 `space.json`（`fdl_core::spaces`）。只依赖 `fdl_core`，不依赖 GPUI。
- **根 crate（`quiet_md`）**：GPUI 应用，即窗口、视图、渲染、菜单和浮层。`main.rs` 把 `fdl_core` 的模块重新导出到 crate 根，`editor/mod.rs` 重新导出 `editor::core` 和 `editor::table_ops`，所以应用里仍然写 `crate::model`、`super::core`。

依赖只能从应用指向 core。core 里的模块只引用 core 里的模块。

```
main.rs ─ 窗口
  └─ app.rs  Workspace（窗口根视图）
       ├─ store.rs        文档库：docs/<uuid>.xml/.md + <uuid>.json（见 FORMAT.md）           [core]
       ├─ spaces.rs       空间：每个空间一个文档库文件夹，本机的空间列表            [core]
       ├─ sidebar / home / search / trash / tree / docmenu / docinfo / modes
       └─ editor::Editor（view.rs）   打开的那篇文档
            └─ editor::Core（core.rs） 文档 + 选区 + 撤销栈                        [core]
```

## 分层

| 层 | 文件 | 职责 | 规则 |
|---|---|---|---|
| 模型 | `model.rs` | `Document` / `Block` / `BlockKind` / `RichText`（文本 + 样式 run）/ 行内对象 `Inline { kind, xml }` | 纯数据。`BlockKind::nests()` 决定哪些 block 能有子级 |
| 格式 | `docxml.rs` | DocxXML ⇄ `Document` | 未知元素原样保留为 `Raw`；行内对象保留原文、读入时解析一次类型；写出的格式稳定，见 FORMAT.md |
| 编辑内核 | `editor/core.rs`、`editor/table_ops.rs` | 所有改文档的操作：输入、删除、合并、缩进、转换、拖动、表格、折叠、行内对象、撤销 | 在 `fdl_core` 里，不碰 GPUI，能直接单测和 fuzz |
| 编辑视图 | `editor/view.rs` + 其余 `editor/*` | 键鼠事件 → Core 调用；浮层、菜单、各 block 的交互 | 改文档只经过 Core（下文） |
| 渲染 | `editor/render.rs`、`editor/text.rs` | block → GPUI 元素；`text.rs` 是自绘富文本元素 | 只读文档 |
| 应用 | `app.rs` 等顶层模块 | 侧栏、主页、搜索、回收站、文档树、导入导出、打印 | 通过 `Store` 读写磁盘 |

## 编辑流程

一次编辑的顺序是固定的：

1. 视图收到事件，调用 `core.checkpoint(kind)`。它记一个撤销快照，把 `generation` 加一，并置 `dirty`。连续输入（同一 block、相邻两次间隔不到 700ms）合成一步。
2. 调用 Core 的操作方法修改 `core.doc` / `core.sel`。
3. 调用 `Editor::changed()`：
   - 先 `core.reveal_caret()`：如果选区（或块选区）两端被折叠藏起来了，就展开把它藏起来的标题或列表项；
   - 有改动时发 `EditorEvent::Changed`，同时刷新查找结果、斜杠菜单和 @ 面板。
4. `Workspace` 收到 `Changed` 后调用 `schedule_save`，500ms 后 `flush()` 写盘。写盘失败时改动保持未保存，顶栏显示错误，切换文档、新建、退出前会询问。保存失败对话框支持重试、重新载入磁盘内容、另存恢复副本；重新载入同时重置编辑器及同文档窗口的状态。退出检查所有窗口，处理单个冲突后重新检查，仍有冲突时不会退出。系统退出阶段仍保存失败的正文存入本地应用数据目录的 `quiet-md/recovery/<文档库标识>/`，下次打开同一文档库时恢复为新文档，不覆盖磁盘原版。

Core 的不变量由 `crates/core/src/editor/fuzz_tests.rs` 在每一步随机编辑后检查：

- 选区落在可见的光标停靠点上，两端在同一作用域（同一单元格或正文）；
- block id 唯一，run 不越界、不重叠；行内对象的 run 里只有 U+FFFC；
- 分栏比例和为 1，表格的合并格不重叠；
- 只有 `nests()` 的 block 和容器（引用、高亮块、分栏、列）有子级；
- 代码块里没有样式和行内对象；
- 存盘再读回结果不变；
- 撤销到底再重做到头，回到同一状态。

### 直接修改的例外

结构性修改（增删、移动 block，合并、拆分文本）全部在 Core 里。少数**只改单个 block 属性**的地方仍在视图模块里通过 `core.block_mut(id)` 直接写，前后同样是 `checkpoint` / `changed`：

- 图片尺寸、裁剪、描述（`image.rs`）
- 倒计时设置（`countdown.rs`）
- 代码块名称（`caption.rs`）
- 图标、封面（`cover.rs`）
- 标题重命名（`view.rs`）
- 若干勾选、折叠切换（`view.rs`、`render.rs`）

它们不改树结构，所以不会破坏上面的不变量。新增的结构性操作一律写进 Core，并在 fuzzer 的 `step` 里加一种随机操作。

### 页面 / 卡片

页面是一个带标题的 block，内容是它的子级，在文档里总是折叠（`Core` 对 `folded` 的处理让内容不进光标停靠点、目录和查找）。打开页面时 `Editor` 用 `Core::page_doc` 把这一页做成一个独立的 `Core` 来编辑，外层的 `Core` 压进 `Editor::outer`；每次改动经 `Editor::graft_pages`（`Core::graft_page`）写回那个 block，每打开一次在外层记一步撤销。存盘、多窗口同步和导出都读 `Editor::root()`，即文档本身。

## 撤销

- 每一步是整篇 `Document` 的快照（`Snapshot`），存在 `VecDeque` 里。上限是 500 步，并且约 256MB；文档再长也至少保留 20 步。
- 文档图标和折叠状态不进历史：撤销和重做时，`keep_outside_history` 保留它们当前的值。
- `generation` 在每次改动（包括折叠）时递增。渲染缓存、目录、字数统计都靠它判断是否需要重算。

快照方案简单可靠，代价是长文档每一步要复制整篇。百万字文档的历史实测中，输入同步帧处理 p50 为 5.06ms；这不包含屏幕呈现延迟，测试版本和口径见 README。

## 渲染与虚拟化

- 页面是一个 GPUI `List`。条目依次是：标题区（`Item::Header`）、每个可见的顶层 block、`Item::Below`（引用列表）。
- 文本、标题、列表这类 block 的子级各自成一行（`flattens`）。容器类 block 的子级画在容器那一行里面。
- `sync_items` 给每一行算一个 key，即 `hash_block`。它和上一帧的 key 比较，只 `splice` 前后缀之外变化的区间，所以只有变化的行重新测量高度。
- `hash_block` 对文本只取长度。原因：列表每帧都会重新测量可见行，同长度的修改（比如对整段 ⌘B）最多让屏幕外某一行的缓存高度暂时过期。对文本本身做哈希，在百万字文档上每次按键要多花约 3ms。实测记录在 `render.rs` 的注释里。
- 滚动条用 vendor GPUI 新增的 `ListState::estimated_scroll_metrics`：没量过的行按平均行高估算（见 vendor/PATCHES.md）。

## 内存与缓存

- 文档图片使用共享缓存，保护各窗口仍在显示的图片。离屏解码缓存超过 64 MiB 时优先淘汰最久未使用的项，其余离屏项在 30 秒后回收；每 2 秒检查一次，同时清理 GPU 图集。最多并发解码两张图片，已失效的排队请求跳过解码。原图不降采样，动图仍保留原有解码与播放方式。
- 已指定宽高的图片到实际可见绘制时才启动加载，避免首页卡片被裁剪的正文图片提前解码。首页文档预览最多缓存最近使用的 128 篇。
- 全文搜索的纯文本通过 `Arc<str>` 在解析缓存、窗口列表和文件历史间共享。切换文档前保存成功、且没有其他窗口使用旧文档时，释放旧文档的完整 XML 冲突检测基线；重新打开时重新建立基线。
- Metal / DirectX 的路径中间纹理按需创建，在后续无路径帧中回收。Apple GPU 的多重采样使用片上内存，保持抗锯齿采样数不变。

## 模块地图

文档引擎（`crates/core/src/`）：

| 模块 | 内容 |
|---|---|
| `model.rs` | 文档模型，包括行内对象类型、`display_title` |
| `docxml.rs` | DocxXML 解析与序列化；`to_inline` 构造行内对象 |
| `store.rs` | 文档库读写、回收站、设置；`store_v4.rs` 负责逐文档元数据、列表缓存、FORMAT 4 迁移和本机状态；`image_path`；`home_dir`（应用的家：设置、主题、空间列表）和 `root_dir`（打开着的空间） |
| `store_conflicts.rs` | 正文冲突副本、逐字段元数据合并、冲突文件收录、系统冲突版本清理；平台通过 `ConflictVersions` 提供不可变快照及清理操作 |
| `file_io.rs` | 同步文件访问钩子；默认 `std::fs`，Apple 应用启动时安装 `NSFileCoordinator`，正文的基线比较和写入在一次协调访问内 |
| `spaces.rs` | 空间：`space.json`（持久 UUID、名字、图标）在空间文件夹里，`spaces.json`（这台设备知道哪些空间、打开的是哪个）在 `home_dir`；第一个空间就是 `home_dir` 本身，之后新建的放在 `home_dir/spaces/<名字>/`，也可以是选的文件夹 |
| `paste.rs` | HTML / Markdown → block（粘贴和导入共用） |
| `markdown.rs` | 导出 Markdown |
| `dialect.rs` | 助手读写正文的 Markdown 方言：`read` 把块读成带 `[b12]` 短号的 Markdown（视频、文件、提醒、@文档写成标签，表达不了的块是 `<keep ref/>`），`write` 写回成块，没改的块原样、改过的留原标识和看不见的属性；`Refs` 是一次 run 里短号到（文档，块标识）的映射。读写都走 `markdown` 的写出和 `paste` 的读入（方言开关） |
| `lang.rs` | 代码语言表 |
| `palette.rs` | 文字色、背景色、高亮块色板（RGBA，不依赖 GPUI；`theme.rs` 转成 GPUI 颜色） |
| `time.rs` | 日期换算、本地时区、当前时间 |
| `editor/core.rs` | 编辑内核 |
| `editor/table_ops.rs` | 表格操作和单元格选区（`CellSel`） |
| `editor/fuzz_tests.rs` | 随机编辑 fuzzer |

应用顶层（`src/`）：

| 模块 | 内容 |
|---|---|
| `main.rs` | 入口；`FDL_SCRIPT` 脚本模式（仅 `devtools` 特性）；重新导出 `fdl_core` 的模块 |
| `guides.rs` | 文档库是空的时放入内置的「开始指南」（只放一次）；有了空间以后，只放进第一个空间 |
| `space_sync.rs` | iCloud / 文件夹变更通知、下载状态与窗口刷新；沿用系统同步，不自建同步协议，有未保存编辑时保留编辑器内容 |
| `apple_files.rs` | Apple 文件协调适配（macOS `objc`、iOS `objc2`）；使用系统授予的 URL、配对的移动通知、拒绝访问错误回传 |
| `space.rs` | 启动时选要打开的空间，没有就整页「创建你的第一个空间」；侧栏顶上的空间切换（两个以上才出现）、新建空间、设置 › 空间；切换时先保存所有窗口，再换文档库、重建窗口 |
| `app.rs` | `Workspace`：两栏窗口、打开 / 新建 / 保存 / 删除、保存状态、提醒调度 |
| `html.rs` / `printing.rs` / `transfer.rs` | 导出 HTML / PDF、打印、导入导出的界面 |
| `clipboard.rs` | 系统剪贴板的 HTML 读取，以及脚本模式的模拟剪贴板 |
| `sidebar.rs` / `tree.rs` | 左栏与文档树（子文档、移动到） |
| `home.rs` / `trash.rs` | 主页、回收站 |
| `search.rs` | 搜索弹窗、高级搜索 |
| `docmenu.rs` / `docinfo.rs` / `modes.rs` | 「…」菜单、文档信息、编辑 / 阅读切换和快捷键面板 |
| `theme.rs` | 设计 token：`craft` 色阶、语义颜色 `Theme::*`、命名颜色的显示色、阴影 `shadow_*`、字阶、笔记面板尺寸 |
| `ui.rs` / `input.rs` | 共用小部件（菜单外壳、菜单行、白色药丸按钮、提示、Toast）、单行输入框 |
| `highlight.rs` | 代码高亮 |
| `assets.rs` | 编进二进制的图标、字体、封面图库 |
| `devtools.rs` | 脚本驱动，只在 `--features devtools` 构建里编入（见 tools/harness/README.md） |

编辑器（`src/editor/`）：

| 模块 | 内容 |
|---|---|
| `view.rs` | `Editor` 实体：状态、键鼠处理、`changed()` |
| `keymap.rs` / `menus.rs` | 快捷键绑定、斜杠菜单和转换菜单的数据 |
| `render.rs` / `text.rs` | 页面渲染、富文本元素 |
| `overlays.rs` | 手柄、斜杠 / + 菜单、块菜单、浮动工具栏 |
| `drag.rs` / `gap.rs` | 拖动 block、点击 block 间隙 |
| `table.rs` / `grid.rs` | 表格（界面部分；操作在 core 的 `table_ops.rs`）、分栏 |
| `image.rs` / `file.rs` / `cover.rs` | 图片、视频或文件、图标与封面 |
| `math.rs` | 公式（katex-rs 生成 HTML，再自行排版） |
| `link.rs` / `links.rs` | 链接面板与卡片；@文档 与引用列表 |
| `button.rs` / `countdown.rs` / `reminder.rs` / `subpages.rs` | 按钮、倒计时、日期提醒、子页面列表，页面 / 卡片 block 和打开的页面标题上方回外层的链接 |
| `emoji.rs` / `emoji_picker.rs` | 表情数据与面板 |
| `catalogue.rs` / `find.rs` / `reading.rs` / `scrollbar.rs` / `caption.rs` | 目录、查找替换、阅读模式与信息行、滚动条、代码块名和图片描述 |

## 界面语言

界面支持简体中文与英文，偏好保存在 `Preferences::english`。静态文案使用 `settings::text` / `label` 的统一映射，成对文案使用 `settings::tr`，带参数的文案使用 `localized_format!`。菜单表保留稳定的原始标签，在显示时翻译；搜索同时匹配英文标签与原有关键词。输入框保留原始 placeholder，在渲染时翻译，切换语言时刷新所有窗口。

用户标题、正文、附件名和已保存的按钮文字不作为翻译键；只有空标题等界面默认值随语言变化。Core 的存储诊断在应用层用已知模板翻译，保留路径、文档 ID 和系统错误原文，文档引擎不依赖界面语言。语言回归检查覆盖界面翻译键、菜单表、日期提醒，以及用户内容和诊断参数的保留。

## 文件夹与文件操作撤销

文件夹是 `docs/<uuid>.json` 中的 `Meta::folder` 条目，只允许文件夹作为父级。Core 的 `store/folders.rs` 负责旧树迁移、层级校验和同级排序；应用的 `folders.rs`、`sidebar_drag.rs`、`home_folder.rs` 负责文件夹页面、拖拽和动画。

新建、复制、重命名、移动、删除和恢复的撤销与文档正文撤销分开。存储层在写锁内记录实际成功的文件操作，避免将其他实例的变化纳入当前操作；异步拖拽落盘后用实际记录替换预览记录。撤销前检查文件状态和层级，正文读自当前磁盘，不恢复旧正文快照。管理操作修改标题时同步修正编辑器及其历史快照中的光标边界。

## 文件夹级同步

当前使用方式是多个设备选择同一个 iCloud Drive 空间文件夹。Apple 适配负责系统文件协调、NSFileVersion 和 NSMetadataQuery；文件传输由系统处理。iOS 文件夹授权通过 `prototypes/ios/files.rs` 的安全书签恢复。iOS 启动时还会查询应用的 iCloud 容器。容器可用时，空间设置通过系统文件管理器在本机与容器之间迁移空间。签名条件和真机验收清单见 [iOS 原型说明](../prototypes/ios/README.md)。
