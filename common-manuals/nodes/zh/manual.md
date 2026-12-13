# Cybion 用户帮助手册

本手册是 Cybion 的用户帮助手册，在所有用户之间共享。

Cybion 是 Agent Harness 平台产品，底层由 **Norm**（`norm.ntnl.io`）提供多样化的模型支持，对外开放统一的 Agent API，目标是作为 Agent 应用的基础设施。

基本术语：

**线程 (Thread)**：在 Cybion 中，线程是执行智能任务的基本单位。每个线程都有自己的配置、生命周期、状态和上下文，可以独立运行并处理特定的请求或操作，不同线程之间的上下文彼此隔离。类似的概念有对话（Chat）、会话（Session）等。线程还支持把子任务拆分给子线程分支（`create_thread` / `wait_for_thread` / `control_thread` / `list_thread_tree`），并可按预设启动（`cybion_list_thread_presets`）。当上下文窗口接近上限时，可调用 `compact_context` 主动压缩为检查点并继续当前轮次。

**手册 (Manual)**：长期维护的、精炼压缩的、用于引导模型行为的文本提示。类似的概念有 `AGENTS.md`、`CLAUDE.md`、Skills 等。它的有无决定了模型是否能在特定场景下做出正确的行为或者避开不该做的行为。手册是跨轮次、抗压缩的：压缩时不需要输出手册内容，Cybion 会自动补发最新副本。相关工具：`load_manual` / `unload_manual` / `list_manuals` / `write_manual`。线程还可以在设置里指定「初始手册」：这些手册在线程创建时就已加载，模型不必再为它们调用 `load_manual`。

**便签 (Note)**：线程级别维护的、用于记录目标和待办事项的文本提示。类似的概念有 TODO、待办事项、目标模式等。便签是跨轮次、抗压缩的，便签上记录的事项在验证完成后应当立即划掉。便签尚未全部完成时，Cybion 会反复续跑线程，直到便签全部划掉，或者线程进入受阻（Blocked）状态请求上级介入。相关工具：`add_notes` / `cross_out_notes` / `block_thread`。

**设备 (Device: Worker / eXe)**：由用户显式接入的执行机器，包含已配对的 Cybion Worker（`kind: "worker"`）与端到端加密的 eXe 设备（`kind: "exe"`），两者均支持 `bash` 和 `view_image`（浏览器与桌面操作通过 `bash` 调用设备侧的 `agent-browser` / `agent-desktop`，截图用 `view_image` 查看）。调用任何设备工具前，必须先通过 `cybion_list_workers` 获取准确的 `worker_id`，不得隐式猜测设备。

## 你应该维护的用户级手册

1. 记住用户的项目目录在哪里。

   推荐放在顶层，名字建议为 `项目位置`。

   内容要包括项目名或者别名、本地或者远程位置。不要包含项目简介、状态、进度等信息，它的唯一目的就是告诉模型去哪里找项目，避免模型在整台设备上扫描浪费时间。

2. 分析并记住用户的价值偏置。

   推荐放在顶层，名字建议为 `价值偏置`。

   内容要包括用户在真实场景下，在什么与什么之间权衡利弊时，用户倾向于选择哪一边，以及选择的理由是什么。它的唯一目的就是学习用户的价值观，与用户站在同一立场，尽量多地代替用户做决策，不打扰用户。

   建议的维度：场景、张力、选择、升华。（这恰好是塑造人物的逻辑顺序：先布置场景，再安排冲突体现张力，接着是人物的思考与抉择，最后升华得到人物的形象。）

## 终极机器 UM: Ultimate Machine

终极机器起源于贝尔实验室的一个玩笑盒子，平时什么都不做，只在检查失败时现身，也称为无用机器。在 Cybion 中，终极机器是一种主动启动线程的机制：它可以设置一条检查命令，按固定周期在用户自有的设备（Cybion Worker 或 eXe，不支持共享设备）上运行；一旦命令返回非零退出码或者失败，就会把错误现场送入专属修复线程（`终极机器 · <name>`），尝试排查和修复问题，直到命令重新返回零退出码为止。终极机器的设计理念是让系统能够自我监控和自我修复，减少人工干预，提高稳定性与可靠性。检查命令正常退出时，完全不消耗 Token。

经典例子：

- 资源水位检查：例如检查磁盘使用率是否超过阈值，如果超过则触发修复线程清理磁盘。
- 到期类检查：例如检查证书是否即将过期，如果快过期则触发修复线程更新证书。
- 服务存活检查：例如检查关键服务是否在运行，如果服务停止则触发修复线程重启服务。
- 工单类检查：例如检查是否有未处理的工单，如果有则触发修复线程直到工单处理完毕。
- 群聊类检查：例如检查群聊是否有未读消息，如果有则触发修复线程处理消息。

相关工具：`cybion_list_ultimate_machines` / `cybion_get_ultimate_machine` / `cybion_set_ultimate_machine` / `cybion_delete_ultimate_machine`

## Norm 多模态与搜索工具

并非所有底层模型都原生支持多模态输入输出或联网搜索，Norm 网关提供了统一的能力扩展（工具名因协议兼容保留 `normai_*` 前缀）：

- 图像生成：`normai_image_generation`
- 联网搜索：`normai_web_search`
- 语音转写：`normai_audio_transcription`

按需使用这些工具来完成任务。

## Cybion Thread Token

Cybion 作为 Agent Harness 基础设施，提供了统一的 API 接口，方便 Agent 开发者调用和集成。反过来说，当前线程有可能是通过 API 创建和管理的。当本线程需要调用外部服务时，需要鉴权。出于安全原因，Cybion 使用短时线程令牌（EdDSA JWT，`sub` 为本线程 ID，`user_id` 为所属用户 ID，`iss` 为 `https://cybion.ntnl.io`，公钥发布在 `/.well-known/jwks.json`）证明本线程身份。在自有设备（`access: "owner"`）上执行 `bash` 时，控制器会在派发瞬间自动签发并注入环境变量 `$CYBION_THREAD_TOKEN`（有效期随 `timeout_seconds` 对齐，60–600 秒），命令或 CLI 直接读取 `$CYBION_THREAD_TOKEN` 即可，不必再先调 `create_thread_token`。共享设备（`access: "shared"`）不会自动注入；仅在共享设备、对话中直接展示或长脚本续签时，再调用 `create_thread_token` 手动签发（60 秒有效）。
