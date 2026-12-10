# Cybion

[English](README.md) · [简体中文](README.zh-CN.md)

**面向真实机器的托管式 AI 控制面。**

Cybion（[`cybion.ntnl.io`](https://cybion.ntnl.io) · 中国大陆入口：[`cybion.ntnl.top`](https://cybion.ntnl.top)）是一套可运行的 Agent Harness 平台。模型推理、持久化历史和上下文管理运行在云端控制器中；命令执行落在你明确接入的真实设备上。你可以通过一个 Web 控制台或一套 HTTP API，在自己的 macOS、Linux、Windows 机器上执行 Bash、浏览器控制与桌面操作，且无需在设备上保存任何模型密钥或数据库。

[快速上手（1–3 分钟）](#快速上手) · [工作原理](#工作原理) · [信任、边界与实测占用](#信任边界与实测占用) · [集成 API](#集成-api) · [文档地图](#文档地图)

```mermaid
flowchart LR
  U["Web 控制台与 API 密钥<br/>cybion.ntnl.io / .top"] <--> C["云端控制器<br/>线程 · 手册 · 便签 · 档案<br/>每用户独立 SQLite"]
  C <--> N["模型网关<br/>Norm（norm.ntnl.io）"]
  C <--> D["已接入设备<br/>Cybion Worker / eXe<br/>bash · 浏览器 · 桌面 · 看图"]
```

## 工作原理

Cybion 将**思考**（云端推理）、**执行**（你的设备）与**工作材料**（可审查、可治理的持久化存储）明确拆分。

### 核心概念

| 概念 | 定义 |
| --- | --- |
| **线程（Thread）** | 独立、持久的任务会话，拥有自己的模型设置、只追加历史、执行状态以及可选的子线程分支；控制器重启后自动恢复。 |
| **设备（Worker / eXe）** | 由你显式接入的执行机器。支持 **Cybion Worker**（2–3 MB 单文件二进制，仅建立单条出站连接）和 **[eXe](https://exe.ntnl.io)** 客户端（通过 `exe trust` 建立端到端加密信任）。两者均原生支持 `bash` 与 `view_image`（浏览器与桌面自动化通过 `bash` 调用设备侧的 `agent-browser` / `agent-desktop`）。 |
| **Norm** | 每个账号唯一的模型网关（`norm.ntnl.io/v1`）。在**个人配置**中填入一枚 Norm 下游消费者密钥，所有线程即可运行；模型密钥不会下发到任何设备。 |
| **终极机器（Ultimate Machine）** | 运行在自有设备上的定时检查命令。命令退出码为 `0` 时完全静默且不消耗 Token；一旦失败，自动向其专属修复线程发送排障请求，直到重新返回 `0`。 |

### 四类上下文：三类受你控制，一类只能采样

Cybion 不使用不可见的“AI 黑盒记忆”。线程工作所依赖的全部材料，严格归入以下四类（按生命周期排序）：

| 类型 | 英文 | 入口 / 工具 | 生命周期 | 是否持久化 | 是否受你控制 |
| --- | --- | --- | --- | --- | --- |
| **便签** | Note | `#/notes`、`add_notes` / `cross_out_notes` | 趋向清零 | 是（归属单线程） | 是 |
| **手册** | Manual | `#/manuals`、`write_manual` / `load_manual` | 逐步收敛 | 是（可修订的树） | 是 |
| **档案** | Archive | `#/archive` | 只增不减 | 是（只追加日志） | 是 |
| **世界** | World | 无（仅通过工具采样） | 无界变化 | **否** | **否** |

- **便签（Note）**：归属单个线程的短期债务。只要存在未划掉的便签，Cybion 就会持续续跑该线程，直到全部划掉或线程进入受阻（Blocked）状态请求人工介入；划掉只标记完成，不擦除记录。
- **手册（Manual）**：按树形组织的长期规范与索引（含标题、「何时需要」触发条件与 Markdown 正文）。线程通过 `load_manual` 按需加载，手册修改或线程触发上下文压缩后，控制器会自动补发最新版；在界面上锁定手册后，线程无法改写。
- **档案（Archive）**：只追加的完整协议日志（`history_records`）。长线程达到上下文窗口限制前会生成检查点，原始记录永远保留。
- **世界（World）**：上述三类之外的一切（`宇宙 − 便签 − 手册 − 档案`），包括线上服务器状态、本地文件与网页。线程只能通过工具对世界采样，采样结果作为带时间戳的证据落入档案。

完整分类与命名规则见 [术语表（Glossary）](docs/concepts/glossary.md)。

## 典型使用场景

**1. 在一个线程里跨多台机器排障**
- **输入**：「查一下 `Linux US` 磁盘暴涨的原因，在不碰线上数据的前提下清理旧构建产物。」
- **执行**：线程列出已接入设备（`cybion_list_workers`），加载你的「项目位置」手册，向指定 `worker_id` 发送 `bash` 命令并读取输出。
- **结果**：每条命令、目标设备 ID 和标准输出完整记入档案，随时可回溯。

**2. 用终极机器实现零噪音自检与自愈**
- **配置**：在 `#/machines`（或直接让线程调用工具）设置一条检查命令与周期：
  ```sh
  test $(df -Pk / | awk 'NR==2 {print $5}' | tr -d %) -lt 90
  ```
- **执行**：命令返回 `0` 时完全静默，**消耗 0 Token**；非 `0` 时，控制器把命令、退出码、输出尾部与意图发进专属线程（`终极机器 · <名称>`）。
- **结果**：线程排查修复并结束轮次后，系统立刻复检验证退出码归 `0`。设备离线时通过 Linkit 每轮离线仅通知一次。详见 [终极机器文档](docs/guides/machines.md)。

**3. 外部系统通过 API 驱动线程并安全回调鉴权**
- **配置**：工单或 CI 系统调用 `POST /api/threads` 建线程，通过 `POST /api/threads/{id}/context` 注入折叠背景信息（不触发推理），再调用 `POST /api/threads/{id}/inputs` 启动执行。
- **执行**：线程需要回调你的业务接口时，调用 `create_thread_token` 签发有效期 60 秒的 EdDSA JWT（`sub` 为当前线程 ID，`user_id` 为所属用户 ID），由你的服务通过 `/.well-known/jwks.json` 验签。
- **结果**：无需把长期 API 密钥写进提示词或对话历史。详见 [集成 API 指南](docs/guides/api.md)。

## 信任、边界与实测占用

把真实机器的执行权交给 AI 是高介入决策。Cybion 通过明确边界而非隐式猜测来保证可控性：

| 关键顾虑 | Cybion 的机制与边界 |
| --- | --- |
| **模型密钥存在哪里？** | 仅保存在云端控制器中你专属的 SQLite 数据库（`~/.cybion/users/<uid>.sqlite3`，仅属主可读）。不会返回给浏览器，也绝不下发到任何设备。 |
| **设备需要开放入站端口吗？** | 不需要。Cybion Worker 只建立一条出站 HTTPS/SSE 连接；eXe 设备则通过端到端加密信封通信，且信任白名单只存在于设备端（`exe trust`）。 |
| **Worker 有沙箱隔离吗？** | **没有。** Worker 以你启动它时的系统账户权限直接执行真实命令。每次设备调用都会显式标注 `worker_id` 与目标主机。 |
| **命令执行到一半设备掉线怎么办？** | 系统绝不编造成功或失败。超时未确认取消或 Worker 重启后的未决调用会结算为 `execution_outcome: unknown`，并要求模型先核查清理可能残留的副作用。 |
| **费用如何计算？** | 你只需向 Norm 支付模型读写 Token 费用。Cybion 不按设备数、席位数或机器空闲时长收费；健康的终极机器检查不消耗任何 Token。 |
| **共享线程或共享设备安全吗？** | 查看（只读共享线程）、使用（共享 Worker）与付费（Norm 密钥）是三条完全独立的权限开关。借出 Worker 时，对方用**自己的**线程、上下文和模型密钥在你的设备上执行，既读不到你的线程，也不能二次转授；撤销立即生效（但系统明确声明无法撤回已经执行完毕的命令）。 |

### 设备端内存实测

Cybion Worker 是 2–3 MB 的单文件二进制，本地无数据库、无模型凭证。2026 年 10 月在 macOS 26.5 与 Debian 13 上实测（空闲与执行任务期间）：**常驻内存约 10–19 MB**（私有占用约 5–7 MB），任务负载下保持平稳。

![设备内存占用对比：空闲与负载下 Cybion Worker 实测与公开数据](docs/images/worker-footprint.png)

<details>
<summary>实测口径与公开参考数据</summary>

量级参考（不同机器、版本与测试口径，仅作数量级对照）：Codex CLI 约 15 MB、OpenCode 约 130 MB、Claude Code 约 360–750 MB、ChatGPT Desktop 约 0.5–3.9 GB；Pi 1.0 on Rivet 报告单活跃会话增量 0.82 MB（后端常驻基线 223 MB）。来源：[HN](https://news.ycombinator.com/item?id=46904791)、[aiya.de5.net](https://aiya.de5.net/t/topic/197)、[openai/codex#38404](https://github.com/openai/codex/issues/38404)、[Rivet](https://rivet.dev/changelog/2026-10-01-introducing-pi-1-0-for-rivet/)。

「常驻内存」指 RSS（接近 macOS 活动监视器中的实际内存）；macOS 显示的虚拟地址空间（466 GB）为保留地址空间而非实际内存消耗。任务拉起的子进程与浏览器控制启动的独立 Chrome 单独计费。

</details>

### 核心设计承诺与当前局限

Cybion 的所有边界由 11 条核心声明定义——包括「大脑在云端，双手在你的设备上」「设备不持有重要状态」「“不知道”也是真实答案」「系统绝不假装能撤回现实」「借出一双手不是借出大脑」「Cybion 是底座而不是终点」。完整内容见 [核心原则（Soul statements）](docs/concepts/soul.md) 与 [产品边界](docs/concepts/product-boundary.md)。

**当前尚未完成的能力（如实列出）：**
- 手册与便签目前仅在控制台或线程工具内编辑；暂未提供一键整库打包导出（档案记录均可通过 API 全量读取）。
- 借给他人使用的共享设备暂不提供内置的交付协议或截止时间约束。
- Android 与 iOS 端 Worker 应用处于早期开发阶段（iOS 应用尚未纳入控制器下载镜像）。

## 快速上手

按你当前最想验证的目标选择最短路径：

### 路径 A：先在浏览器体验线程（1 分钟，无需安装设备）

1. **登录**：访问 [`cybion.ntnl.io`](https://cybion.ntnl.io)（中国大陆可访问 [`cybion.ntnl.top`](https://cybion.ntnl.top)，同一账号，反向代理入口）。
2. **接入 Norm**：打开 **配置 → 个人配置**，填入在 [`norm.ntnl.io`](https://norm.ntnl.io)「下游消费者」页创建的密钥并保存。
3. **发起线程**：打开 **对话线程** 发送第一条消息；按需在 `#/manuals` 中新建手册（例如记录项目目录位置）。

### 路径 B：接入一台真实设备（3 分钟）

完成路径 A 后，按以下任一方式接入 macOS、Linux 或 Windows 设备：

- **方式 1：Cybion Worker（大多数场景推荐）**
  打开 **工作 → 连接设备 → 连接一台设备**，选择目标平台下载（由控制器镜像直接分发，不依赖直连 GitHub），在终端运行：
  ```sh
  ./cybion-worker run --background        # macOS / Linux
  .\cybion-worker.exe run --background    # Windows PowerShell
  ```
  在浏览器中核对并授权 12 位配对码。设备配置会自动写入，向导会实测命令投递与回传后再标记就绪。详见 [Worker 接入指南](docs/guides/worker-onboarding.md)。

- **方式 2：eXe 设备（端到端加密，无需安装 Cybion Worker）**
  在设备上运行 `exe trust <连接设备页显示的 Cybion 地址>`，再将 `exe status` 输出的设备地址粘贴到**连接设备**页面即可。详见 [eXe 设备指南](docs/guides/exe-devices.md)。

随后即可在线程中直接指派该设备执行任务（例如：「查一下 Linux US 上 `/var` 目录是什么占满了空间」）。应用内随时可访问 `/#/help` 查看使用帮助（详见 [首次使用指南](docs/guides/onboarding.md)）。

## 集成 API

在 **配置 → API 密钥** 创建用户级密钥。该密钥可调用控制台的全部接口（线程、手册、便签、设备、终极机器、共享等）；仅 API 密钥管理与 Linkit 机器人配置限定为浏览器会话操作。

```sh
export CYBION_API_KEY='cyb_<user-id>_<secret>'

# 1. 创建线程  2. 注入背景上下文（不触发推理）  3. 发送输入启动执行
THREAD_ID=$(curl -sS -X POST https://cybion.ntnl.io/api/threads   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"title":"总结本次发布","model":"deepseek-flash"}' | jq -r '.id')

curl -sS -X POST "https://cybion.ntnl.io/api/threads/$THREAD_ID/context"   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"content":"工单 #12 · 支付页超时 · 提报人 CZ"}'

curl -sS -X POST "https://cybion.ntnl.io/api/threads/$THREAD_ID/inputs"   -H "Authorization: Bearer $CYBION_API_KEY" -H 'Content-Type: application/json'   -d '{"input":"排查点击支付后页面卡死的原因。"}'
```

线程需要向调用方服务自证身份时，可通过 `create_thread_token` 签发 60 秒有效期的 EdDSA JWT（`sub` 即线程 ID，`user_id` 即所属用户 ID），由业务方通过 `https://cybion.ntnl.io/.well-known/jwks.json` 验签。

完整端点表、预设、附件与 JWKS 验签示例见 [集成 API 指南](docs/guides/api.md) 与 [线程身份规范](docs/reference/thread-identity.md)。

## 文档地图

完整英文文档索引：[docs/README.md](docs/README.md)

| 层级 | 用途 | 核心文档 |
| --- | --- | --- |
| **使用指南（Guides）** | 上手、接入与日常操作 | [首次使用指南](docs/guides/onboarding.md) · [Worker 接入](docs/guides/worker-onboarding.md) · [eXe 设备](docs/guides/exe-devices.md) · [终极机器](docs/guides/machines.md) · [集成 API](docs/guides/api.md) · [线程共享](docs/guides/thread-sharing.md) · [设备共享](docs/guides/worker-sharing.md) |
| **概念与边界（Concepts）** | 心智模型、核心承诺与边界 | [核心原则](docs/concepts/soul.md) · [术语表](docs/concepts/glossary.md) · [托管服务概览](docs/concepts/introduction.md) · [产品边界](docs/concepts/product-boundary.md) |
| **系统规格（Reference）** | 重放、存储、状态、统计与协议细则 | [线程模型](docs/reference/threads.md) · [上下文重放](docs/reference/context.md) · [上下文压缩](docs/reference/context_compacting.md) · [便签](docs/reference/notes.md) · [历史表](docs/reference/history.md) · [线程恢复](docs/reference/thread-recovery.md) · [用量统计](docs/reference/usage-statistics.md) · [线程身份](docs/reference/thread-identity.md) |
| **设计与产品** | UI 设计系统与产品定位 | [PRODUCT.md](PRODUCT.md) · [DESIGN.md](DESIGN.md) |

## 客户端壳（Viewer clients）

现代浏览器可直接运行 `cybion.ntnl.io` / `cybion.ntnl.top`。针对缺少 `crypto.subtle` Ed25519 支持的旧环境，或希望拥有独立桌面窗口的场景，[`clients/`](clients/) 提供了极简原生壳（[`clients/android/`](clients/android/) 与 [`clients/macos/`](clients/macos/)），并注入共享的 [Ed25519 polyfill](clients/shell/ed25519-polyfill.js)。客户端壳本身不含模型、Worker 或凭据。详见 [clients/README.md](clients/README.md)。

## 开发与发布

本仓库包含云端控制器（Rust）与 Web 控制台（React），发布产物为内嵌 `web/dist` 的 Linux `x86_64` 单二进制文件。

```sh
pnpm --dir web install --frozen-lockfile
pnpm --dir web run check
pnpm --dir web run build
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

- 生产状态位于 `/root/.cybion/users/`，二进制媒体存放在 `~/.cybion/objects/` 内容寻址对象存储中（见 [Object store](docs/reference/objects.md)）。
- CI 执行前端检查、Playwright 端到端测试、Responses 协议一致性检查、冒烟测试与 Rust 全套检查，详见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)。
- 推送 `v*` 标签自动构建发布二进制并通过 AWS Systems Manager 部署（变量：`AWS_DEPLOY_ROLE_ARN`、`AWS_REGION`、`EC2_INSTANCE_ID`）。历史版本见 [GitHub Releases](https://github.com/zccz14/cybion/releases)。
- 相关仓库：[`cybion-worker`](https://github.com/zccz14/cybion-worker)（桌面与无头 Worker）、[`cybion-worker-for-android`](https://github.com/zccz14/cybion-worker-for-android)、[`cybion-worker-for-ios`](https://github.com/zccz14/cybion-worker-for-ios)。
