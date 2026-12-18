# MaaPetit 本地开发

默认中文交流。在 dev_offline 上保留现有改动和用户数据。仅本地交付，不自动提交、推送、创建 PR、发布或同步上游。上游贡献和 CI 文档供参考，不作为本地门禁。只读任务不写入文件、配置、记忆或 Git 状态。

## 离线边界

- 禁止恢复自动更新、遥测、截图或日志上传、Webhook、在线兑换码及未授权的外部服务。桌面 Web 服务和局域网访问均须单独主动开启，限本机回环及私有 IPv4，配对后方可控制。禁止公网探测、浏览器管理通知及远程更新。独立 daemon 仅限本机。
- 桌面聚合站默认开启，允许用户关闭。只允许 HTTPS 直连 xbgd.sanha2333.cn 公开查询、订阅检查和本地缓存。禁用发布、点赞、热词上报、身份管理、远程图片和自动拜访。星空码拜访必须由用户主动触发。
- 个人通知仅允许桌面用户绑定的 QQ 和微信，保留同机原有 QQ 开关及绑定。仅通过 HTTPS 直连 q.qq.com、bots.qq.com、api.sgroup.qq.com、ilinkai.weixin.qq.com。仅用于扫码、验证、授权和发送测试、任务报告、进度、特殊渔获及订阅提醒。凭据只存系统凭据库，不随包分发。所有外部请求禁用重定向和代理，不外发截图、日志、个人游戏 UID。旧配置、环境变量和异常回退不得绕过这些限制。保留本地自动化、OCR、ONNX、诊断、IPC 与必要的回环通信。
- 同步上游或引入依赖时检查来源、锁文件、安装脚本、下载与外发路径。区分开发环境取依赖、游戏自身流量和 MaaPetit 运行期行为。
- 游戏截图和诊断图保存前遮黑右下角 UID，整帧用 diagnostics.diagnostic_image(frame, full_frame=True)。保护原件、密钥、配置和日志。不要将本机路径、个人 AI 配置、运行数据、临时目录或构建产物纳入版本管理。

## 修改约束

- src/maapetit/ 使用 Python 3.12。新增动作和识别器在 agent/main.py 显式导入，保留 TaskStopped，避免长阻塞。键鼠通过 Runtime 和 mouse_guard，以逻辑键名操作，按 GameDisplayProfile 适配 16:9、16:10 和 21:9。
- client/src/ 是 React 前端，client/src-tauri/src/ 是桌面宿主，crates/maapetit-core 提供 HDR 等核心功能，maapetit-daemon 仅限本机。ai/ 中的配置技能仅在用户要求配置应用时使用。
- 不改已发布的 tasks/、options/ 中的 name。日常不改 interface.json、客户端清单和锁文件中的应用版本。依赖变更同步对应锁文件，Python 通过 ort_ctypes.py 复用推理库，不引入 torch 或 onnxruntime。OCR 模型变化同步 build/resource-models.lock.json 和 THIRD_PARTY_NOTICES.md。
- $ 文案同步 resource/i18n/zh_cn.json 与 en_us.json。docs/zh-cn 和 docs/en-us 保持镜像，维护 docs/nav.json，正文不用原始 HTML。用户可见变化或需署名的重构写 changelog.d/<slug>.<feat|opt|fix|refactor|docs>.md 单级列表，不直接改 CHANGELOG.md。

## 本地测试与上游同步

- 本仓库持续开发，长期保留根目录 `.venv/` 和 `client/node_modules/`。首次准备或依赖变化时在根目录按需运行 `uv sync --frozen` 和 `pnpm --dir client install --frozen-lockfile`，复用本机依赖缓存。同步上游后按锁文件变化更新对应环境。
- 常规测试直接复用项目环境，不将开发依赖放入临时目录，不随测试清理，不提交。仅日志、截图、临时脚本和任务专用产物按本机规则清理。

- 依赖就绪后，从仓库根目录运行 `.venv/Scripts/python.exe -B scripts/test_local.py`。本地常规套件包含脚本 MODULES 列出的 Python 通用测试和全部前端单测。并行执行，从命令启动到退出须少于 20 秒。达到或超过 20 秒时定位慢项、优化并复测，仍超时则报告实际耗时与原因，不得调高预算或把超时算作通过。
- 个人分支只保留有独立价值的用例。不维护普通砍树、沿线砍树、盲走砍树和内陆钓鱼的专项模拟套件。同步上游时不恢复这些文件或等价模拟，按行为检查改名或拆分后的用例。保留通用的离线边界、隐私、停止、异常恢复和防误操作检查。
- 仅在明确授权同步上游时合入变更。同步时对照本分支审查 AGENTS.md、测试入口、配置及新增或恢复的用例。保留本地规则和 20 秒预算，避免重新引入已精简的重复模拟、PR 或发布门禁。新行为补充必要覆盖，耗时场景按需单独验证。
- 合入上游先处理冲突和离线边界，编译前核对新增调用、导入、依赖与已删除的联网模块，尤其检查自动合并的代码。合并后运行本地常规套件，专项测试聚焦冲突涉及的行为和高风险变更，不因上游新增了测试文件就一律执行。交付时列出测试取舍、实际通过与跳过情况、常规总耗时和各专项耗时。仅查看上游差异时无需执行同步后验证。
- 专项可用 `uv run --frozen pytest tests/test_<模块>.py`，核对全库时用 `uv run --frozen pytest` 和 `pnpm --dir client test`。专项、依赖安装、构建、类型检查、Rust 和真实客户端验收分别计时。不得将常规套件结果表述为全库通过。

## 验证和交付

- 合并独立的文件检查和检索，复用输入、环境与覆盖范围未变的验证结果。文档和单模块改动先做针对性检查，跨模块改动跑本地常规套件。不要让常规计时与大型编译、依赖安装或重型专项测试争用资源。失败后定位原因，修复后复验受影响部分，不为耗时目标跳过失败或削弱断言。
- Python 代码按需运行 uv run --frozen ty check，前端构建用 pnpm --dir client run build。清单、锁或模型变动运行 uv run --no-project python scripts/release.py check（会写 .build）。Rust 改动复用现有工具链、MSVC、SDK 和编译缓存，默认对受影响 crate 做增量 cargo check --locked。涉及运行行为时按风险补充 cargo test --locked，已覆盖编译检查的测试无需再跑同范围 check。
- 同步上游时不例行构建完整 Release。明确要求打包或验证发布构建时，先核对已有产物与当前源码、锁文件、前端资源和构建选项。输入一致就复用，否则按需增量构建。Windows 便携版须内嵌生产前端，直接用 Cargo 构建时启用 tauri/custom-protocol。精简打包后从解压副本验证主程序、运行库、资源和 Agent，保留旧包与开发环境。
- 全链路离线验收需断网启动、观察进程外发并实测本地任务和停止行为。界面验收检查实际受影响状态。遵守本机无窗口和清理规则，未获可见交互授权时说明缺口。交代结果、耗时、失败和未验证范围，区分测试与真实验收。
