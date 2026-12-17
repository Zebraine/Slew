# 参与开发

行为观察与架构约束见 [AGENTS.md](AGENTS.md)。项目规格放在 `docs/architecture/`，架构决策见 [ADR 索引](docs/adr/)。实验记录与未定稿规格分别留在本地 `experiments/` 和 `specs/`。

## 环境与检查

使用 `rust-toolchain.toml` 固定的 Rust 1.100.0 及 `Cargo.lock`。独立 GPUI 0.3.0 的 Linux 构建需要 Wayland、X11/XCB、xkbcommon、Fontconfig 和 Noto 字体，运行桌面还需 Vulkan 驱动。Debian/Ubuntu 安装命令见[构建说明](README.zh-CN.md#从源码构建)。
macOS 需要带 Metal 工具链的完整 Xcode。Windows x64 使用 MSVC，调试和发布构建都需要 Windows SDK 的 `fxc.exe`。

Rust 代码改动执行以下检查：

```sh
cargo fmt --all -- --check
cargo fetch --locked
cargo check --workspace --all-targets --all-features --locked --offline
cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings
cargo test --workspace --all-features --locked --offline
cargo test -p logisim-agent -p logisim-file --locked --offline
git diff --check
```

`crates/logisim-ui` 负责 GPUI 控件与渲染，编辑行为归入 `crates/logisim-editor`。改动依赖时用 `cargo tree -p logisim-editor --edges normal,build,dev --locked --offline` 核对无界面边界。Agent 与文件编解码器需单独测试，发布用的 Agent 也要单独构建，防止 GPUI 启用的 `serde_json/preserve_order` 改变 Agent 的 JSON 键序。

插件改动还需构建实际 Wasm，运行通用 ABI 校验与各插件的专用检查器；
完整命令见 [CI 配置](.github/workflows/ci.yml)。界面改动需实窗验证，结束后关闭本次窗口与测试进程。
纯文档改动检查格式、链接和内容一致性；只报告实际完成的验证。

冻结现有 ITA 对照用例及断言。用户依赖的 legacy 行为继续作为 logisim-rs 回归；仅记录参考程序偶然行为的用例标为历史证据，后续单独审查归档或移除。新功能按项目规格验证。

## 工程格式回归

新功能和性能测试仅面向原生 `.lrs`。旧版 `.circ`（legacy）仅维护已有子集的读写、显式导出、转换和恢复。仓库在 [examples/course/circ/](examples/course/circ/) 归档十份课程 XML，插件路径按归档目录调整。兼容性回归使用这些副本、内联 XML 或临时文件。发布包只收录原生电路示例。

原生文件以四字节 `LRS\0` 和大端 u16 版本 1 开头，随后为定长容器的 packed CBOR。数字字段键和枚举编号属于磁盘契约，现有字段及枚举变体的声明顺序须冻结。涉及含义或编号的变更须另立版本并保留迁移入口。未知字段、版本和重复键均拒绝。解码先检查 8 MiB 文件、128 层嵌套、100 万个值、每个容器 65,536 项和每段文本 256 KiB 的上限，再校验文档引用与元件语义。

复测编解码可运行 `cargo run --release --locked --offline -p logisim-file --features codec-study --bin lrs-codec-study -- 81 examples/course/single-cycle.lrs large-rom-pla`。对同一份 DTO 记录 compact JSON、CBOR、Postcard 的字节数和解析、写入 p50/p95，完整打开与保存另计。Postcard 仅供对照。

载荷格式标记为 `logisim-rs-project`。顶层字段 `version`、`main`、`circuits`、`plugin_sources` 与 `format` 一同必填。电路按持久 ID 排列，`display_order` 保存项目中的显示顺序。子电路与外观端口引用持久 ID，接口和外观边界从定义重建。ROM 的 `contents` 用左闭右开的非零区间表示，PLA 按行保存输入、输出连接。编解码定义见 [原生文档模型](crates/logisim-file/src/native.rs) 和 [元件属性](crates/logisim-file/src/native/component.rs)。

变更文档字段时运行两条往返测试。原生保存后应能重开并生成相同字节。旧格式导出后应能重建同一文档，遇到有损转换则须在写文件前报错。桌面验收分别覆盖未命名工程首次保存、已绑定工程直接保存、另存为切换绑定和显式转换副本。核对实际编码与扩展名、最近文件、覆盖目标的原字节备份，以及原生与旧版恢复槽。Agent 用同一会话在转换后直接保存，核对原路径与格式。

恢复路径改动先用 `cargo test -p logisim-rs --bin logisim-rs recovery --locked --offline` 检查两种格式的恢复与锁交接。持锁窗口应排除其他写入者，释放后即使子进程仍持有同一文件描述的副本，下一个窗口也应能立即接手。用完整桌面测试分别覆盖默认并行和 `-- --test-threads=1`，核对恢复后的内容、脏状态、目标格式与最近文件。

示例只通过工程编解码器生成，禁止手写二进制。用 `logisim-agent lrs inspect --input FILE.lrs` 核对文档字段。单独构建 release 版 `logisim-agent` 后运行 `python3 examples/agent/build_showcase.py` 和 `cargo test -p logisim-file showcase --locked --offline`。脚本打开原生示例，在临时目录显式导出并重开旧版副本，核对探针值和转回原生格式后的完整字节。打包后运行 `python3 .github/scripts/test_package.py <归档路径>`，用包内 Agent 复测示例与插件。

用 `cargo build -p logisim-examples --release --locked --offline` 构建 G16 工具。修改汇编后先用 `target/release/cpu-tool assemble 程序.asm 程序.hex` 更新镜像，再运行以下命令生成并校验两份工程。

```sh
target/release/cpu-tool generate examples/game/snake.hex plugins/input/input.wasm plugins/display/display.wasm examples/game/game.lrs
target/release/cpu-tool generate examples/game/ping-pong.hex plugins/input/input.wasm plugins/display/display.wasm examples/game/ping-pong.lrs
target/release/cpu-tool check examples/game
```

## 无界面性能基线

在仓库根目录执行 `cargo build -p logisim-bench --release --locked --offline`，再执行 `target/release/logisim-bench single-cycle --runs 20`。负载可选 `wide`（独立 32 位加法器，每步改变一路）、`deep`（串联 NOT）、`single-cycle`（课程 CPU）或 `plugin`（课程寄存器文件）。用同一逻辑核顺序运行，每个负载至少三个独立进程；保存每次 stdout JSON、提交、工具链、CPU 和模块哈希。

每个进程记录一次从载入到首次收敛的 `cold_ms`，含模块载入、同步和 stable 计划编译；`plugin_instance_ms` 是另取一个已载入模块的实例化样本。每轮从复位开始；预热 3 轮后计时。两条时钟轨迹分别为 128 和 512 个 tick，组合负载每轮施加 512 次输入。寄存器文件每个 tick 先收敛新写入数据，再推进时钟并收敛。每次收敛及完整迭代分别计算最近秩 p50/p95；时钟负载另按奇偶 tick 分组，以区分两个边沿的开销。吞吐按有效迭代总数除以累计执行时间。时钟负载看 `ticks_per_s`，组合负载看 `iterations_per_s`。状态读取、四态轨迹校验、复位和 JSON 输出均在热计时区间外。步数、tick 数、插件读出/采样调用按单轮报告。跨进程吞吐极差除以中位数的目标为 ≤5%，基准耗时不作 CI 断言。

仅基准程序默认启用 `plugin-metrics`。用 `cargo run -p logisim-bench --release --no-default-features --locked --offline -- plugin --runs 20` 复核无埋点吞吐。桌面和 Agent 默认构建均关闭埋点。比较候选时保留两个二进制，在同一核心交替运行，分别比较完整 tick 吞吐及 outputs、transition 的 p95。

JSON 的 `plugin_phases` 分为 cold、reset 和 hot。reset 累计计时轮次开始前的初始化与输入复位。hot 的 `plugin_schedule_ns` 包含 outputs、transition 和 commit 调度，`guest_ns` 是其中 guest 分配缓冲及分派调用的墙钟时间。每种操作各自报告时延、信号槽数、两种传输的调用数、实际线上字节和有效状态字节。帧状态复制时间是 encode/decode 的子项；冷态 load_dependency、instantiate_stable 也含子阶段。缺席的 span 表示零次。只相加同一层的非重叠区间。

阶段 1 的课程寄存器文件对照使用同一 Wasm，保持每轮 512 tick、两次 settle/tick，以及四态摘要 `a2689cffb70ff825`。课程 CPU 对照为 128 tick，摘要 `73171884c0465aad`。宿主候选须达到插件吞吐提升 10% 或 outputs/transition 全调用 p95 降低 20%，且课程 CPU 稳定退化不超过 5%。在 i5-12600KF 上尝试合并同一输出帧的 UTF-8 文本校验，寄存器文件无埋点吞吐由 3,074 变为 3,072 tick/s，已撤回。

桌面快照构造可独立运行 `cargo test --release --locked --offline -p logisim-rs single_cycle_snapshot_cost -- --ignored --nocapture`；它使用真实视图适配器，不启动窗口。

[阶段 5 单线程热路径记录](apps/logisim-bench/comparisons/evaluator-hotpath.md)列出了 stable 与事件路径的热点、固定核交替测量方法，以及按负载区分的冷热结果。

### 复现 Agent 多会话测量

Linux 上先用 `cargo build --release --locked --offline -p logisim-agent` 构建，再运行 `python3 apps/logisim-bench/comparisons/agent-sessions.py`。脚本用课程 CPU 工程副本，以单连接运行 1、2、4 个 MCP 会话，各重复五次。每个会话交替发送 32 对 tick/state 请求，每次等待完整响应。工程打开与含插件加载的仿真初始化单独计时。检查两个 MCP 响应表示，并用顺序 CLI 的完整轨迹校验摘要，校验在热计时区间结束后进行。

可用 `--agent-cpus` 指定收发线程核集、`--worker-cpus` 为四个会话各指定一个逻辑核，并用 `taskset` 将客户端绑定到另一物理核。JSON 含每轮吞吐、各会话 p50/p95、服务进程峰值 RSS 和 worker 调度时间。汇总按五轮取中位数，尾延迟取每轮最慢会话的 p95。

### ABI 4 插件与私有模块缓存

桌面、Agent、检查器与基准统一使用 [Wasmtime 36.0.20 与 ABI 4](docs/adr/0005-wasmtime-only-abi4-plugin-runtime.md)。SDK 的 `export_plugin!(handler, …)` 直接导出 `logisim_abi4_wasmtime`。`Describe` 返回的 manifest 使用 `ABI_VERSION` 和 `Execution::default()`。更新随附模块时按 CI 命令重新构建六个模块，核对提交字节，逐个运行 `logisim-plugin-check MODULE` 和专用检查器，再运行 G16 检查。构建 Wasm 前在同一 shell 中设置以下变量，避免依赖的 panic 位置嵌入构建机器的 Cargo 目录。

```sh
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
```

宿主用 wasmparser 在编译前校验整个模块，禁止主机导入。每个实例最多使用 16 MiB 线性内存。Agent 为每个实例预留 16 MiB 加保护页，桌面沿用 Wasmtime 的默认虚拟地址预留。两个宿主均独立限制内存和表增长，每次请求最多 1,000 万个 fuel 单位。Cranelift 编译池最多使用 6 个线程。桌面与 Agent 各自复用最多 16 个编译模块，缓存预算为 64 MiB。每次打开仍按工程路径读取文件并校验定义。

Linux 上只信任当前用户和系统管理员控制的本地目录。逐级校验祖先，缓存根目录须为 0700，记录须为当前用户的 0600 普通文件。标准系统 /tmp 的粘滞位允许在其下创建私有测量目录。共享账号、可被其他主体更改的挂载及已失陷的当前账号均超出信任范围。

持久记录绑定缓存格式版本、源 Wasm 的 SHA-256、引擎版本、目标/CPU 特性、编译配置和 fuel 预算。校验整条记录后才复制到 Wasmtime 专用的一次性私有目录。机器码装载发生在 Wasmtime 内部，自有代码使用安全 API。校验和用于发现损坏，目录所有权负责来源信任。manifest、ABI、工程保存的身份和工具定义在加载路径上照常验证。

磁盘缓存分为 16 组，每组 2 路，每条上限 16 MiB。并发发布使用同文件系统的唯一临时目录和原子 rename。同组可同时保留两个不同的键。运行中创建的临时目录随本次打开结束而清理，异常终止留下的临时目录可在退出所有使用该缓存的应用后随整个缓存删除。损坏、权限和写入异常保留原 Wasmtime 运行方式并报告诊断。空缓存首开仍有编译和写入成本。

在 Linux 上选两个可用逻辑核运行下列命令。计时器按工程读取至首次 settle 统计，随后校验完整四态轨迹。脚本只把缓存写入私有临时目录，stdout 的 JSON 保存每次打开的分相、诊断、进程峰值 RSS 和缓存大小。

```sh
cargo build --release -p logisim-bench --features engine-study --locked --offline
python3 apps/logisim-bench/comparisons/module-cache.py --cpu 15 --peer-cpu 14
```

## 代码与测试

按职责在现有 crate 中扩展，避免课程电路特例。回归覆盖受影响的四态、实例隔离、编辑历史、文件往返与失败路径。
UI 文案集中于 `crates/logisim-editor/locales/`，使用 `tr` / `tf!`，控件 ID 不依赖翻译。

测试由所属模块的 `#[cfg(test)] mod tests;` 加载：小套件放 `tests.rs`，大套件按功能拆到
`tests/`，共享辅助代码放 `support`。跨模块流程放 crate 根测试入口；不为测试扩大生产 API，
不从其他用例文件导入辅助函数。

## Git 分支与提交规范

- 新分支只允许使用 `feat/`、`fix/`、`refactor/`、`perf/`、`docs/`、`chore/`、`experiment/` 前缀或发布分支 `release/vX.Y.Z`（X、Y、Z 为数字）。主题名用小写 kebab-case，如 `refactor/extract-editor`。
- 主题分支合并后删除。此前保留的历史分支作为归档，不批量改名或清理。
- 提交标题遵循 Conventional Commits，格式为 `<type>(<scope>): <imperative summary>`，整行小写，最多 72 个字符。用祈使句概括单一改动，如 `docs(adr): record the desktop migration plan`。
- 重大架构变更须在 `docs/adr/` 按[模板](docs/adr/README.md)记录背景、决策、影响和验证方式，并更新索引。

按用户当次指令暂存与提交。默认每步验证后按最小范围提交并推送 origin，再进入下一步。网络失败可以重试，不强制推送或覆盖远端改动。提交前检查以下内容。

```sh
git diff --check
git diff --cached --check
git diff --cached --stat
```

### Git 白名单

`.gitignore` 默认忽略所有路径，仅允许下列文件入库。

- 必要的 Rust 源码、Cargo/工具链文件、LICENSE 和 Git/构建配置。
- `crates/logisim-editor/locales/` 与自带插件 `locales/` 中编译必需的词条。
- 根目录 `README.md`、`README.zh-CN.md`、`CONTRIBUTING.md`、`AGENTS.md` 及 `assets/` 中的 README 截图。
- Agent 指南 `docs/agent.md`、`docs/agent.zh-CN.md`，以及 `docs/adr/*.md`、`docs/architecture/*.md`。其余 `docs/` 文件留在本地。
- `apps/logisim-bench/comparisons/` 中逐项列入白名单的对照记录与脚本。
- `examples/{course,game,agent}/*.lrs`、`examples/course/circ/*.circ`、`examples/game/*.{asm,hex}`、`examples/agent/{README.md,build_showcase.py}` 和自带插件的 `plugins/*/*.wasm`。

`specs/`、`experiments/`、`fixtures/`、`resources/`、缓存及构建产物留在本地，不作为构建依赖。
新增必要文件同步调整白名单，不用 `git add -f`。示例使用相对插件路径；更新模块后重新校验定义匹配和示例。

## 发布

在发布候选提交上完成审计。用同一组 Linux 目标程序和六个已校验的 Wasm 独立打包两次，比较归档 SHA-256，并从解压包验证 Agent、桌面、工程转换和恢复。将归档、验证记录和发布说明草稿保存在本地 `experiments/`。候选验收通过后，实际发布仍需单独确认。

1. 更新 workspace 版本，推送 `release/vX.Y.Z` 分支并确认构建通过。
2. 对通过检查的同一提交创建并推送附注标签 `vX.Y.Z`，标签须与 workspace 版本一致。
3. 标签构建通过后自动创建 Release；说明保持简短，附平台包与 SHA-256 校验文件。

发布流程见 [release.yml](.github/workflows/release.yml)。提供 Linux/Windows x86-64 和 macOS Apple Silicon；
v0.1.0 额外保留 Intel macOS；v0.2.0 起不再提供 Intel macOS。各平台分别构建桌面和 Agent。打包器在启动 GUI 前通过 `--print-plugin-runtime` 核对运行时、ABI 与 Linux 私有磁盘缓存支持，并将结果保存为包内 `desktop-runtime.json`。各平台用相同的构建产物打包两次并比较 SHA-256。打包时固定 tar、gzip 和 ZIP 时间戳，核对六个 ABI 4 模块的字节并运行检查器，使用包内 Agent 加载模块并回放示例。
普通分支构建不发布 Release；既有标签与资产不强制覆盖，修复先提交到版本分支。
