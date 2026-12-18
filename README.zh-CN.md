# logisim-rs

[English](README.md) | [简体中文](README.zh-CN.md)

[![Rust 1.100.0](https://img.shields.io/badge/Rust-1.100.0-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![CI](https://github.com/Zebraine/logisim-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Zebraine/logisim-rs/actions/workflows/ci.yml)
[![GitHub Downloads](https://img.shields.io/github/downloads/Zebraine/logisim-rs/total?logo=github)](https://github.com/Zebraine/logisim-rs/releases)
[![MIT License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**logisim-rs** 是用 Rust 净室开发（cleanroom）的数字逻辑电路编辑与仿真工具。你可以在桌面上搭建电路、观察实时信号、逐拍推进时钟，也可以用无界面 Agent 自动操作同一工程。

桌面使用独立的 **GPUI 0.3** 实现工作台、电路画布和实时仿真控件。

<p align="center">
  <img src="assets/workbench-light.png" alt="浅色工作台中正在编辑的流水线 CPU" width="49%">
  <img src="assets/workbench-dark.png" alt="深色工作台上实时变化的信号颜色" width="49%">
</p>

## 功能

- 用门电路、导线、算术、复用与译码、时序、存储和输入输出元件搭建层次化电路，自定义子电路外观和端口。
- 从真值表（最多 **12 个输入**）或表达式（最多 **32 个输入**）生成组合电路，两者都支持 **32 个输出**。
- 仿真四态信号，实时查看导线值和信号颜色。
- 导入可编辑的旧版 `.circ` 库和供 ROM 或 RAM 使用的 Logisim `v2.0 raw` 格式 `.hex` 镜像。用 Wasm 插件扩展元件目录。
- 可选英语或简体中文、浅色或深色主题、三种强调色和两种界面密度，支持自定义快捷键。
- 支持自动保存、崩溃恢复和可选的单代 `.bak` 备份。可在电路或外观编辑器中调整取景范围，按自定义倍率导出 PNG。

## 快速开始

### 下载与运行

从 [Releases](https://github.com/Zebraine/logisim-rs/releases) 下载对应平台的压缩包和 `.sha256` 文件。核对校验和后，先**完整解压**再启动。

| 平台 | 桌面 | 无界面 Agent |
| --- | --- | --- |
| Linux x86-64 | `./logisim-rs` | `./logisim-agent` |
| Windows x86-64 | `logisim-rs.exe` | `logisim-agent.exe` |
| macOS 15+（Apple Silicon） | 打开 `Logisim rs.app` | `./logisim-agent` |

Ubuntu 24.04 构建的 Linux 包需要 Vulkan 驱动、Wayland 或 X11、xkbcommon、Fontconfig 和 ALSA 运行库。建议安装 Noto Sans、Noto Sans Mono 和 Noto Sans CJK SC，分别用于西文、代码和中文。Windows 和 macOS 包未经签名或公证。

### 第一个电路

1. 选择**文件 → 新建**。从左侧目录将**按钮**和 **LED** 放到画布上，选中元件即可查看属性。
2. 选择**导线**工具（`W`），从按钮输出端拖到 LED 输入端。也可以从导线中段拖出分支。
3. 选择**交互**工具（`P`）并按住按钮。LED 会亮起，松开后熄灭。
4. 按 `Ctrl+S` 保存，文件名以 `.lrs` 结尾。标题栏会提示是否有未保存的修改。

要试用时钟，请通过 **文件 → 打开…** 打开[计数器](examples/agent/counter.lrs)。执行六次**仿真 → 时钟步进**（`Ctrl+T`），`Count` 探针应显示 **3**。

- **自动时钟**（`Ctrl+K`）启动时钟。工具栏显示目标频率（默认 4 Hz）和实际频率。
- **就绪**表示已启用传播且电路已稳定。选择**暂停**，再用**单步仿真**（`Ctrl+I`）传播一批事件。选中元件即可在检查器中查看实时值和操作控件。
- `V` 选择，`W` 导线，`T` 文字，`U` 隧道，`R` 旋转。`Ctrl+Z` 撤销，`Ctrl+Shift+Z` 重做。macOS 上这些快捷键中的 `Ctrl` 用 `Cmd` 代替。
- 打开**文件 → 设置**可调整语言、时钟步进频率、主题、密度、编辑器默认值、快捷键、自动保存和恢复。`Ctrl+F` 在当前聚焦的目录或设置面板内搜索。

桌面端固定使用**稳定态**仿真，先收敛组合逻辑，再采样状态。如果以前选用事件传播，当数据和时钟输入同时变化时，触发器现在可能采样到不同的值。预检不支持的电路回退到事件传播。

在**设置 → 外观 → 最大帧率**中可选择 60 Hz、120 Hz（默认）或垂直同步。实时画布更新和镜头移动受所选上限和屏幕刷新率限制，垂直同步跟随屏幕刷新率。仿真时钟独立运行。

在**设置 → 外观**中选择浅色或深色模式及配色方案（默认、Ayu、Gruvbox、Nord、Catppuccin 或 Solarized）。默认方案沿用所选强调色，其他方案自带强调色。**自定义颜色**优先级最高，按模式分别保存 8 种工作台与画布颜色和 6 种信号颜色。点击色块调节 RGB 滑块，或输入 `#RRGGBB` 即可实时预览。可重置单项或当前模式下的全部自定义颜色。

桌面端与 Agent 保存 v19 偏好。读取 v18 及更早支持的版本时使用默认配色方案，无自定义颜色。旧版偏好缺少 `appearance.max_frame_rate` 时默认使用 120 Hz。保存时移除已停用的运行时和仿真模式字段。[Agent 会话](docs/agent.md)通过 `--mode auto|stable|event` 独立选择模式。

## 插件

选择 **项目 → 加载 Wasm 插件…** 打开独立的 `.wasm` 文件。插件定义图形、端口、属性、动作和行为。宿主负责校验模块与定义，不执行 Java 或分析 JAR 文件。

- 工程先从电路目录解析相对路径，再尝试备用绝对路径。**设置 → 高级 → 插件备用目录**可额外指定一个查找同名模块的目录。
- 在 **项目 → 项目选项… → 修复缺失插件…** 中定位依赖。缺失或不匹配的模块会明确显示为不可用，直至修复。
- 桌面端、Agent 和命令行工具仅支持 **Wasmtime 与 ABI 4**。七个随附模块的版本均为 1.0.0。请用当前 SDK 构建的模块替换不兼容的模块。

每个实例的线性内存上限为 16 MiB，每次请求的预算为 1,000 万个 Wasmtime fuel 单位。稳定态执行故障会暂停仿真并丢弃待提交的状态转换。**重置仿真**会重建实例。

### Lumen 输入输出

加载 [`plugins/lumen-io/lumen-io.wasm`](plugins/lumen-io/lumen-io.wasm) 即可使用五个 LumenSoC 外设。它们均在时钟上升沿采样，高电平复位。

- **ANSI 终端**以 16 色显示 80×25 个字符。用交互工具点击**扩展键盘**后，可将 ASCII 文本、导航键及 Ctrl+字母组合键送入其 255 字节的队列。按 Shift+Escape 释放焦点。`keys_hex` 动作可直接输入十六进制字节，例如 `6c756d656e0a`。
- **像素阵列**以 1 倍或 2 倍比例显示 160×120 的 RGB332 帧缓冲区。可见区域外最多保留 128 个非零字，引脚复位后仍保留。存满后会忽略对新地址的写入，向已有地址写零可释放空间。
- **实时时钟**在桌面窗口可见且仿真启用时与主机的 UTC 时间同步。运行时间仍按每 1,000 个仿真时钟周期一毫秒累加。Agent 使用设置的起始时间，默认为 2026-01-01 00:00:00 UTC。
- **扩展蜂鸣器**显示音调和队列状态。默认音频输出设备可用时，桌面版会实时播放音符。暂停或重置仿真会停止播放。Agent 不播放声音。

### Wasmtime 缓存

桌面端和 Agent 各自在内存中复用最多 16 个已编译模块。每次加载都检查选定的文件和工程保存的定义。各元件实例的运行状态相互独立。

Agent 默认仅使用内存缓存。在 Linux 上，可在子命令前加上 `--wasm-cache DIR`，以便跨进程复用已编译的模块。请选择不含 `..` 的私有绝对路径，该路径独立于 `--root`。Agent 和桌面端使用不同的缓存键。

Linux 桌面检查所有者和权限后，将编译后的机器码缓存在偏好文件旁的 `wasmtime-cache-v1/` 目录。请将这个私有目录放在可信本地文件系统上。目录不可用或记录损坏时，Wasmtime 会从源模块编译，桌面向 stderr 报告原因。删除缓存前请先退出桌面。Windows 和 macOS 在内存缓存未命中时从源模块编译。

## 示例

| 目录 | 推荐起点 |
| --- | --- |
| [多级中断流水线](examples/agent/pipeline-interrupt/README.md) | 观察五级 RISC-V 流水线如何处理中断嵌套。默认的分层电路不使用隧道，主面板有 95 个元件和 5 处导线交叉。可选择三种布局和布线预设重新生成项目。 |
| [LumenOS 1.0](examples/agent/lumenOS/README.md) | 启动 [LumenSoC RV32IM 电路](examples/agent/lumenOS/lumen_soc.lrs)，登录后运行 `py /demo/art.py`，在像素阵列上绘制湖畔落日。 |
| [`examples/course/`](examples/course/) | 用课程模块探索[单周期 CPU](examples/course/single-cycle.lrs)、[流水线](examples/course/redirect-pipeline.lrs)、[分支预测](examples/course/dynamic-branch-prediction.lrs)和[中断](examples/course/nested-interrupt.lrs)。 |
| [`examples/game/`](examples/game/) | 打开[贪吃蛇](examples/game/game.lrs)或[乒乓球](examples/game/ping-pong.lrs)，查看 G16 汇编源码和 `.hex` 镜像。 |
| [`examples/agent/`](examples/agent/) | 按[示例指南](examples/agent/README.md)试用计数器、[加法器](examples/agent/adder.lrs)和[插件寄存器文件](examples/agent/register-file.lrs)。 |

发布包中的电路示例全部采用原生 `.lrs` 格式。源码仓库在 `examples/course/circ/` 下保留十份旧版课程电路，供兼容性回归使用。

移动工程时请保持 `examples/` 与 `plugins/` 的相对位置，或在项目选项中重新定位插件。

## 导出图片

1. 在电路或外观编辑器中选择 **文件 → 导出图片…**。预览沿用当前视角和主题。按住鼠标左键或中键拖动即可平移，滚动或双指捏合可围绕指针缩放。
2. 在 **视图缩放** 中输入百分比，或选择 **适应窗口**、**100%**。点击 **匹配当前视图** 可恢复画布视角。**显示网格** 只影响本次导出。
3. 选择 **1×** 至 **4×**，或输入 `0.25` 至 `8` 之间的 **导出倍率**。像素尺寸会实时更新。每边最多 32,768 像素，总计最多 33,554,432 像素。
4. 点击 **选择路径…**，由 CPU 渲染当前画面。使用建议的 `<电路名>.png` 或输入新文件名后保存。在路径选择器中点击 **取消** 可返回预览，保留取景范围和倍率。覆盖已有图片前需要确认。

## 工程格式

**文件 → 打开…** 和 **最近项目** 都能打开 `.lrs` 和旧版 `.circ` 文件。新功能和性能测试仅面向原生 **`.lrs`**。

- **原生 `.lrs` v1** 使用二进制 CBOR，为电路、元件和导线保留持久 ID。子电路实例和自定义外观端口通过这些 ID 引用对象，导线端点保留坐标。新工程和 **另存为…** 默认使用该格式。Wasm 模块仍是外部依赖。
- **旧版 `.circ`（legacy）** 继续读写已冻结的 Logisim-ITA v2.16.2.2 XML 子集。导入不完整时会报告省略内容并保护原文件。导入的库成为可编辑快照。其他编辑器可能丢弃 `agent-id` 等扩展属性。
- **保存**和崩溃恢复沿用打开时的格式。**另存为…** 会切换当前文件。要保存为 XML，请选择 **旧版 Logisim (*.circ)** 并确认，扩展名须与格式一致。
- 另存为旧版格式时会先检查 XML 能否完整保留工程内容，若有丢失则停止写入并报告原因。要转换出独立副本并保持原文件绑定，请使用 [Agent](docs/agent.md) 的 `project_convert` 命令。

## 无界面 Agent

[v0.7.0 Agent 旗舰示例](examples/agent/lumenOS/README.md)通过 JSON CLI 搭建 LumenSoC 的全部 14 个电路。运行 `python3 examples/agent/lumenOS/verify_lumenos.py --jobs 4` 即可执行 RV32IM 自检，启动一次 LumenOS，再从登录界面的检查点并行运行四个独立的 Shell 会话。

`logisim-agent` 通过 JSON CLI 和 MCP 提供 34 项操作，支持设置、工程编辑、网表、电气检查、仿真、[声明式测试](docs/agent.md#declarative-tests)和 VCD 导出。目录共 67 项，包括可用 `add_component` 添加的 66 个种类和用 `add_plugin` 添加的 1 个动态条目。

运行 `logisim-agent schema --format markdown` 可导出 [API 参考手册](docs/agent.md#api-exports)。使用 Python 3.10 或更高版本时，可通过 `logisim-agent script run build.py --output board.lrs` 运行可信的 [Python 脚本](docs/agent.md#python-scripts)。宿主会自动提供带类型提示的 SDK。如需独立使用，可运行 `logisim-agent sdk python --output logisim_agent.py` 导出 SDK。

使用 `logisim-agent project create --path board.lrs --main Board --id-seed demo/v1` [新建原生工程](docs/agent.md#creating-a-native-project)。可选的种子让重复构建生成相同的工程文件。通过[批次内别名](docs/agent.md#batch-aliases)，可在一次 `project_patch` 中定义并实例化子电路，用 `project_snapshot` 查看元件边界和端口名称，再用 `project_save` 保存。

要[按端口名连线](docs/agent.md#connecting-ports)，请将以下两行依次发送给 `logisim-agent cli`，并将 `ID_FROM_CREATE` 替换为第一条命令返回的 `data.session_id`。这个批次放置一个引脚、一个非门和两个 LED，所有导线坐标均由自动布线器计算。

```jsonl
{"tool":"project_create","arguments":{"path":"lights.lrs","id_seed":"lights/v1"}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]},{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"inv","position":[100,0]},{"op":"add_component","circuit":1,"kind":"LED","alias":"top","position":[200,-40]},{"op":"add_component","circuit":1,"kind":"LED","alias":"bottom","position":[200,40]},{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"io"},"to":{"alias":"inv","port":"in0"}},{"op":"connect_net","circuit":1,"endpoints":[{"alias":"inv","port":"out"},{"alias":"top","port":"in"},{"alias":"bottom","port":"in"}]}]}}
```

使用 [`extract_subcircuit`](docs/agent.md#extracting-a-subcircuit) 可在一次补丁中将选定元件移入可复用的子电路，并自动为新实例重新连线。紧接着使用 [`set_appearance`](docs/agent.md#subcircuit-appearance)，即可在布线前指定符号尺寸和端口位置。修改已有符号或使用 `reset_appearance` 恢复默认外观时，父电路中的导线坐标保持不变。

使用 [`layout_circuit`](docs/agent.md#component-layout) 根据逻辑端点列表为尚未布线的元件自动布局。使用 [`route_nets`](docs/agent.md#batch-routing) 批量布线，让局部信号直接连线，并为长距离或拥塞的信号选择命名隧道。使用 [`auto_partition`](docs/agent.md#partitioning-a-sheet) 将相互连接的元件分组提取为带标签的子电路。可通过 [`project_metrics`](docs/agent.md#schematic-metrics) 比较导线总长度、交叉点数和隧道数。

多个会话和测试可以共享编译好的电路模板。仿真稳定后，用 `simulation_checkpoint` 保存检查点，用 `simulation_restore` 恢复状态，或用 `simulation_fork` 创建独立会话。[检查点与分支](docs/agent.md#checkpoints-and-forks)在内存中保留输入、RAM、寄存器、插件状态和时钟计数。

使用[组合逻辑验证](docs/agent.md#combinational-verification)工具 `simulation_truth_table` 生成真值表，或用 `circuit_equivalence` 比较两个电路。自由输入位不超过 16 位时，Agent 会穷举所有二进制输入。对于更宽的输入，Agent 使用确定性采样。两种模式默认都会检查四态边界情况，并在发现差异时返回首个反例。

使用 `logisim-agent test --spec suite.json --jobs 4` 或会话内的 `simulation_batch` [并行运行测试套件](docs/agent.md#parallel-test-suites)。每个用例可以从初始状态或检查点开始。CLI 默认串行执行，使用 `logisim-agent cli --jobs 4` 可并行处理独立会话，仍按输入顺序返回结果。宿主可在命令前添加 `--memory-limit-mib N` 设置[进程内存预算](docs/agent.md#memory-budget)，默认为 512 MiB。

可向根电路中的插件实例发送[键盘事件](docs/agent.md#keyboard-events)，模拟按键的按下和释放。插件目录列出了键盘动作及其支持的按键。

从解压目录运行以下命令，查看元件目录（Windows 使用 `.\logisim-agent.exe`）。

```sh
./logisim-agent project catalog
```

[Agent 参考手册](docs/agent.md)介绍 MCP 配置、会话限制、仿真控制、补丁属性、持久 ID、插件和开发阶段 JSON `.lrs` 文件的迁移方法。

## 从源码构建

使用仓库固定的 Rust 1.100.0 工具链。GPUI 0.3 在 macOS 上需要带 Metal 工具链的完整 Xcode，在 Windows 上需要 MSVC 和含 `fxc.exe` 的 Windows SDK。Debian 或 Ubuntu 用户请安装 Vulkan 驱动和以下依赖。

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 fontconfig \
  fonts-noto-core fonts-noto-mono fonts-noto-cjk
```

在仓库根目录获取依赖并运行桌面。省略 `--offline` 后的参数即可在启动时跳过示例。

```sh
cargo fetch --locked
cargo run -p logisim-rs --release --locked --offline -- examples/course/redirect-pipeline.lrs
```

获取依赖后可运行工作区检查。插件验证和发布检查见 [CONTRIBUTING.md](https://github.com/Zebraine/logisim-rs/blob/main/CONTRIBUTING.md)。

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets --all-features --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
cargo test --workspace --all-features --locked --offline
```

## 架构与文档

桌面宿主把 `logisim-ui` 工作台与无界面的 `logisim-editor`、仿真器、文件编解码器和插件宿主连接起来。Agent 共享同一电路模型。详见[架构决策](https://github.com/Zebraine/logisim-rs/tree/main/docs/adr/)和[项目约定](https://github.com/Zebraine/logisim-rs/blob/main/AGENTS.md)。

## 已知限制

- **设置 → 编辑器** 可设置新标签的字体（界面字体、等宽或衬线）、字号、粗体和斜体。已记住的模板保留手动编辑的字体。找不到系统衬线字体时，衬线选项会回退到比例字体并发出警告。
- 深色模式为自定义封装图形和插件边界增加轮廓。插件内部的对比度由插件作者控制。
- 人工验证覆盖 Linux Wayland 和 X11 桌面以及 Linux x86-64 Agent。Windows 和 macOS 的界面尚未验证。

## 许可证

原创代码采用 [MIT 许可证](LICENSE)。
