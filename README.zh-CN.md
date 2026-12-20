<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="Slew logo">
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.100.0-orange?style=for-the-badge&logo=rust&logoColor=white" alt="Rust 1.100.0"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/v/release/Zebraine/slew?include_prereleases&style=for-the-badge&label=version" alt="当前版本"></a>
  <a href="https://github.com/Zebraine/slew/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Zebraine/slew/ci.yml?style=for-the-badge&label=CI" alt="CI"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/downloads/Zebraine/slew/total?style=for-the-badge&logo=github" alt="下载数"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue?style=for-the-badge" alt="MIT 许可证"></a>
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong>
</p>

# Slew

使用 Rust 与 [GPUI](https://www.gpui.rs/) 净室开发的现代化数字逻辑电路编辑器与仿真器，同时提供原生桌面工作台与可脚本化的无界面 CLI（`slew-cli`）。

既可以在桌面端搭建层次化电路、观察实时四态信号与逐拍推进时钟，也可以通过带类型标注的 Python SDK 和命令行自动化构建、布线、等价性验证并仿真同一份 `.lrs` 工程。

## 特性

- **层次化原理图编辑**：内置门电路、导线、算术、复用译码、时序、存储与 I/O 元件，支持自定义子电路符号以及真值表/表达式综合
- **桌面端与命令行共用稳定态仿真引擎**，支持四态信号实时着色、有界反馈迭代、无环组合子电路内联、64 路位切片组合等价性验证与多核并行批量仿真
- **可脚本化 CLI 与强类型 Python SDK**：八组 `slew-cli` 命令，支持将电路图、子电路符号与实时仿真帧无界面导出为 PNG，提供面向 LSP 的 `.pyi` 类型导出（`python init`）、确定性分层布局、拥塞感知布线与原子子电路拆分
- **Wasmtime ABI 5 插件体系**在沙箱中运行 WebAssembly 外设（含 ANSI 终端、像素帧缓冲、键盘、实时时钟与桌面 PCM 蜂鸣器），无需 WASI 或宿主导入
- **原生桌面工作台**：独立 GPUI 0.3 界面，支持 60/120 Hz/VSync 帧率限制、6 套浅/深色配色与自定义颜色、中英双语、可预览 PNG 导出及崩溃恢复

## 界面预览

<p align="center">
  <img src="assets/workbench-light.png" alt="Slew 浅色工作台编辑流水线 CPU" width="49%">
  <img src="assets/workbench-dark.png" alt="Slew 深色工作台显示实时信号颜色" width="49%">
</p>

## 快速开始

### 下载运行

前往 [Releases](https://github.com/Zebraine/slew/releases) 下载 Linux x86-64、Windows x86-64 或 macOS Apple Silicon 压缩包及 `.sha256` 校验文件，核对后**完整解压**，即可启动 `./slew`（macOS 为 `Slew.app`，Windows 为 `slew.exe`）与 `./slew-cli`。

### CLI 与 Python 脚本

以下命令假定 `slew-cli` 已在 PATH 中。在解压目录中运行时，Linux 和 macOS 请使用 `./slew-cli`，Windows 请使用 `.\slew-cli.exe`。

```bash
slew-cli inspect check examples/cli/counter.lrs
slew-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]'
slew-cli render examples/cli/counter.lrs --ticks 6 --output counter.png
slew-cli python init demo && slew-cli run demo/circuit.py
slew-cli run examples/cli/pipeline-interrupt/build_pipeline_interrupt.py -- --verify
slew-cli run examples/cli/lumenOS/verify_lumenos.py -- --jobs 4
```

执行 `slew-cli --help`（或在任意子命令后加 `--help`）可逐层查看 `run`、`python`、`inspect`、`sim`、`render`、`convert`、`serve` 与 `config` 的用法与示例。

### 精选示例

| 示例 | 亮点 |
| --- | --- |
| [多级中断流水线](examples/cli/pipeline-interrupt/README.md) | 五级 RISC-V 嵌套中断 CPU：主面板仅 95 个元件、5 处交叉、全图 0 隧道，支持三种 Python SDK 预设一键重建。 |
| [LumenOS 1.0](examples/cli/lumenOS/README.md) | 基于 RV32IM 与 Wasm 外设启动的交互式极简系统，可体验 Shell、RAMFS、斐波那契与像素阵列日落演示。 |
| [`examples/course/`](examples/course/) 与 [`examples/game/`](examples/game/) | 原生 `.lrs` 单周期/流水线 CPU、动态分支预测以及 G16 贪吃蛇/乒乓球游戏。 |
| [`examples/cli/`](examples/cli/) | 计数器、加法器与插件寄存器文件入门示例。 |

## 文档索引

仓库内的详细文档统一使用英文维护于 [`docs/`](docs/README.md)：

| 文档 | 内容 |
| --- | --- |
| [桌面工作台指南](docs/desktop.md) | 入门操作、快捷键、稳定态仿真、帧率控制、配色主题、偏好设置与 PNG 导出 |
| [无界面 CLI 指南](docs/cli.md) | 八组命令、宿主参数、Wasmtime 缓存、声明式测试与长连接 JSON 协议 |
| [Python SDK 指南](docs/python-sdk.md) | 强类型电路建模（`slew`）、LSP `.pyi` 配置与脚本内布局/布线/分区策略 |
| [Wasm 插件指南](docs/plugins.md) | ABI 5 加载与依赖解析、内存与 fuel 限制、Lumen I/O 外设与模块缓存 |
| [工程格式说明](docs/formats.md) | 原生 `.lrs` v1 二进制 CBOR 契约、冻结的旧版 `.circ` 兼容范围与转换命令 |
| [路线图](docs/roadmap.md) 与 [架构决策](docs/adr/README.md) | 已完成的里程碑、后续计划与完整 ADR 记录 |

## 从源码构建

使用仓库固定的 **Rust 1.100.0** 工具链（`rust-toolchain.toml`）。请分开构建桌面端与 CLI，避免 GPUI 特性影响 CLI 的 JSON 键顺序：

```bash
cargo fetch --locked
cargo build --release --locked --offline -p slew-cli
cargo run -p slew --release --locked --offline -- examples/course/redirect-pipeline.lrs
```

<details>
<summary>各平台编译桌面 GUI 所需系统依赖</summary>

仅编译桌面端时需要（单独编译 `slew-cli` 无需以下依赖）：

- **Debian / Ubuntu：** `sudo apt-get update && sudo apt-get install -y build-essential pkg-config libasound2-dev libfontconfig-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1 fontconfig fonts-noto-core fonts-noto-mono fonts-noto-cjk`（另需 Vulkan 驱动）
- **macOS：** 带 Metal 工具链的完整 Xcode
- **Windows x64：** MSVC 与包含 `fxc.exe` 的 Windows SDK

完整测试、插件校验与发布打包步骤见 [CONTRIBUTING.md](CONTRIBUTING.md)。

</details>

## Acknowledgements（致谢）

Slew 离不开以下项目的启发与支持：

- **Logisim-ITA**（`v2.16.2.2`）：本项目的历史行为参考来源与旧版 `.circ` 兼容目标。
- **[GPUI](https://www.gpui.rs/)**（Zed Industries）：驱动当前原生桌面工作台、电路画布渲染与实时仿真交互。
- **[egui](https://github.com/emilk/egui)**：在迁移至独立 GPUI 之前，曾驱动本项目早期版本的桌面界面。

感谢这些项目的作者与所有贡献者。

## License（许可证）

原创代码采用 [MIT 许可证](LICENSE)。
