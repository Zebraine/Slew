<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="Slew logo">
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.101.0-orange?style=for-the-badge&logo=rust&logoColor=white" alt="Rust 1.101.0"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/v/release/Zebraine/slew?include_prereleases&style=for-the-badge&label=version" alt="当前版本"></a>
  <a href="https://github.com/Zebraine/slew/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Zebraine/slew/ci.yml?style=for-the-badge&label=CI" alt="CI"></a>
  <a href="https://github.com/Zebraine/slew/releases"><img src="https://img.shields.io/github/downloads/Zebraine/slew/total?style=for-the-badge&logo=github" alt="下载数"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.1-blue?style=for-the-badge" alt="MITNC-1.1 许可证"></a>
</p>

<p align="center">
  <a href="README.md">English</a> | <strong>简体中文</strong>
</p>

# Slew

Slew 是用 Rust 独立实现的数字逻辑电路编辑器与仿真器，采用净室开发方式，提供基于 [Rune](https://github.com/anomalyco/rune) 的原生桌面工作台与可脚本化的无界面 CLI（`slew-cli`）。

既可以在桌面端搭建层次化电路、观察实时四态信号与逐拍推进时钟，也可以通过带类型标注的 Python SDK 和命令行自动化构建、布线、等价性验证并仿真同一份 `.lrs` 工程。

## 特性

- **层次化原理图编辑**：内置门电路、导线、算术、复用译码、时序、存储与 I/O 元件，支持自定义子电路符号以及真值表/表达式综合
- **桌面端与命令行共用稳定态仿真引擎**，支持四态信号实时着色、有界反馈迭代、无环组合子电路内联、64 路位切片组合等价性验证与多核并行批量仿真
- **统一管理电路库与 Wasm 插件**，可复用只读电路快照、预览更新影响，并用[便携包 `.lrsb`](docs/formats.md#portable-bundles) 一并分享工程及其依赖
- **可脚本化 CLI 与强类型 Python SDK** 提供十组 `slew-cli` 命令，支持将电路图、子电路符号与实时仿真帧无界面导出为 PNG，提供面向 LSP 的 `.pyi` 类型导出（`python init`）、确定性分层布局、拥塞感知布线与原子子电路拆分
- **Wasmtime ABI 5 插件体系**在沙箱中运行 WebAssembly 外设（含 ANSI 终端、像素帧缓冲、键盘、实时时钟与桌面 PCM 蜂鸣器），无需 WASI 或宿主导入
- **Rune 桌面工作台**采用 GPU 加速渲染，支持 60/120 Hz/VSync 帧率控制、[性能浮层](docs/desktop.md#performance-overlay)、6 套浅/深色配色与自定义颜色、中英双语、PNG 导出预览及崩溃恢复

## 界面预览

下图展示 Rune 桌面工作台的 Gruvbox 浅色与 Nord 深色主题：

<p align="center">
  <img src="assets/workbench-light.png" alt="Slew 浅色工作台（Gruvbox，100% 缩放）展示原生 v4 仪表与四位十六进制数码管" width="49%">
  <img src="assets/workbench-dark.png" alt="Slew 深色工作台（Nord，100% 缩放）展示 LumenSoC 实时信号与八位十六进制数码管" width="49%">
</p>

## 快速开始

### 下载运行

前往 [Releases](https://github.com/Zebraine/slew/releases) 下载 Linux x86-64（提供通用 `.tar.gz` 与面向 Ubuntu 24.04+ / Debian 13+ 的 `.deb`）、Windows x86-64 或 macOS Apple Silicon 产物及 `.sha256` 校验文件。核对校验和后，Debian/Ubuntu 用户可直接执行 `sudo apt install ./slew_*_amd64.deb` 安装（自带桌面图标、`.lrs` 关联及 `/usr/share/slew/` 示例）；或完整解压便携压缩包后运行 `./slew`（macOS 为 `Slew.app`，Windows 为 `slew.exe`）与 `./slew-cli`。

发行包已包含全部七个官方插件。从源码运行依赖插件的示例前，请先按[从源码构建](#从源码构建)中的步骤同步插件。

### CLI 与 Python 脚本

以下命令假定 `slew-cli` 已在 PATH 中。在解压目录中运行时，Linux 和 macOS 请使用 `./slew-cli`，Windows 请使用 `.\slew-cli.exe`。

```bash
slew-cli inspect check examples/counter.lrs
slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]'
slew-cli sim run examples/instruments.lrs --ticks 20
slew-cli render examples/counter.lrs --ticks 6 --output counter.png
slew-cli python init demo && slew-cli run demo/circuit.py
slew-cli run examples/scripts/build_all.py -- --verify --quick
slew-cli run examples/scripts/verify_lumenos.py -- --jobs 4
```

执行 `slew-cli --help`（或在任意子命令后加 `--help`）可逐层查看 `run`、`python`、`library`、`bundle`、`inspect`、`sim`、`render`、`convert`、`serve` 与 `config` 的用法与示例。

### 精选示例

| 示例 | 亮点 |
| --- | --- |
| [入门电路](examples/README.md) | 用四位加法器、计数器和双读端口寄存器文件练习输入与观测。 |
| [原生 v4 仪表](examples/instruments.lrs) | 第 2 个时钟节拍结束时复位解除，仿真在断点处暂停。继续运行，观察四位十六进制计数值和低字节 LED 灯条。点击 **Boot** 可再次复位并重新启用断点。 |
| [RISC-V 处理器](examples/pipeline-interrupt.lrs) | 四个单周期和六个五级流水线电路都用八位十六进制显示器显示 `LedData`，可观察转发、分支预测和嵌套中断。 |
| [贪吃蛇](examples/game.lrs) 和 [乒乓球](examples/ping-pong.lrs) | 共用 G16 处理器和外设库，游戏逻辑来自汇编程序。 |
| [LumenOS 1.0](examples/lumen_soc.lrs) | 在 RV32IM 上启动交互式 Shell，体验 RAMFS、斐波那契和像素阵列日落演示。输入 `halt` 后，仿真在 HALT 断点处暂停，可查看十六进制显示器和 LED 灯条。 |

[示例指南](examples/README.md)列出全部 17 个电路、3 个共享库以及 Python SDK 重建与验证命令。

## 文档索引

仓库内的详细文档统一使用英文维护于 [`docs/`](docs/README.md)：

| 文档 | 内容 |
| --- | --- |
| [桌面工作台指南](docs/desktop.md) | 入门操作、快捷键、稳定态仿真、帧率控制、配色主题、偏好设置与 PNG 导出 |
| [无界面 CLI 指南](docs/cli.md) | 十组命令、宿主参数、Wasmtime 缓存、声明式测试与长连接 JSON 协议 |
| [Python SDK 指南](docs/python-sdk.md) | 强类型电路建模（`slew`）、LSP `.pyi` 配置与脚本内布局/布线/分区策略 |
| [Wasm 插件指南](docs/plugins.md) | ABI 5 加载与依赖解析、内存与 fuel 限制、Lumen I/O 外设与模块缓存 |
| [工程格式说明](docs/formats.md) | 原生 `.lrs` v1–v4 CBOR 格式、`.lrsb` 便携包、`.circ` XML 支持与转换命令 |
| [路线图](docs/roadmap.md) 与 [架构决策](https://github.com/Zebraine/slew/blob/main/docs/adr/README.md) | 已完成的里程碑、后续计划与完整 ADR 记录 |

## 从源码构建

使用 `rust-toolchain.toml` 指定的 **Rust 1.101.0** 工具链。工作区将 `anomalyco/rune` 固定在 `5cd6a1a`。CLI 可独立构建，无需桌面或音频库。

```bash
cargo fetch --locked
cargo build --release --locked --offline -p slew-cli
target/release/slew-cli library sync --lockfile plugins.lock.json
cargo run -p slew --release --locked --offline -- examples/redirect-pipeline.lrs
```

同步命令会从 [Zebraine/slew-plugins](https://github.com/Zebraine/slew-plugins) 下载缺失或有变动的模块，并按 `plugins.lock.json` 校验。请将生成的 `plugins/` 目录与 `examples/` 保持在同一层级。添加 `--verify-only` 可离线校验本地文件。

<details>
<summary>各平台编译桌面 GUI 所需系统依赖</summary>

桌面端在 Linux 上使用 Vulkan，在 Windows 上使用 DirectX 12，在 macOS 上使用 Metal。

- **Debian / Ubuntu** 编译时需要 ALSA 开发头文件，离屏测试也需要 Vulkan 驱动。以下命令会一并安装 Mesa 的 Lavapipe 软件驱动。

  ```sh
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libasound2-dev \
    libwayland-client0 libx11-6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 \
    libvulkan1 mesa-vulkan-drivers fontconfig fonts-noto-core fonts-noto-mono fonts-noto-cjk
  ```

- **Windows x64** 使用 MSVC 与 Windows SDK。
- **macOS** 使用 Xcode 和标准 macOS SDK。

工作区检查、原生桌面验证与发布打包步骤见 [CONTRIBUTING.md](https://github.com/Zebraine/slew/blob/main/CONTRIBUTING.md)。

</details>

## Acknowledgements（致谢）

- **Logisim-ITA**（`v2.16.2.2`）启发了本项目的净室实现，也是兼容旧版 `.circ` 文件时的历史行为参考。
- **[Rune](https://github.com/anomalyco/rune)** 是当前原生桌面工作台使用的 GPU 渲染框架。
- 从 `v0.6.x` 到 `v0.7.4`，桌面端使用 Zed Industries 的 **[GPUI](https://www.gpui.rs/)**。最早的版本使用 **[egui](https://github.com/emilk/egui)**。

感谢这些项目的作者与所有贡献者。

## License（许可证）

原创代码采用 [MIT + No Capture License (MITNC-1.1)](LICENSE)。
