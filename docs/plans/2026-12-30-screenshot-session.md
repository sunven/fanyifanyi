# 截图翻译会话拥有完整交接

## 当前阶段与推荐范围

用户选择继续架构报告中的第三个候选。前两项已分别提交为 f1a31fd 与 e9e469d，
本轮只审视截图翻译。用户已回复“按推荐”，确认保留现有可见行为、归拢会话
职责并补足完整交接的回归。实现与验证已完成，结果记于文末。

## 现状与 deletion test

- screenshot.rs:11–57 的 Session 只记录捕获中及选区窗口，start 负责防重、
  关闭快捷翻译浮窗、捕获并打开选区。按钮和全局快捷键共用该入口。
- region.rs:211–324 的 Region 同时拥有选区绘制、任务、OCR 缓存、重试引擎、
  状态提示，以及裁剪 → OCR → 翻译 → 打开截图阅读浮层 → 发起历史写入 →
  关闭选区的完整时序。
- Esc 和取消按钮直接移除选区窗口；任务失效依赖 GPUI 窗口、弱 Entity、
  Task 的释放以及 Tokio AbortRequest。尚未复现迟到结果造成开窗或历史泄漏。
- Capture 拥有私有 TempDir。全图与裁剪图独立存储；Reader 持有裁剪图 Arc，
  使选区关闭后仍可切换原图。

现有截图测试覆盖几何、重试准备、阅读布局、真实裁剪清理和 Vision OCR，
缺少经过同一 interface 的会话取消、失败保留选区与成功交接测试。单纯移动
Region::submit 或合并文件只会移动复杂度。深化现有 screenshot module，
让交接约束、任务所有权和测试集中，才会增加 depth 与 locality。

## 推荐保留的行为

| 场景 | 本轮约定 |
| --- | --- |
| 再次触发 | 捕获中不重复发起；选区存在则激活选区。已打开的截图阅读浮层不阻止新截图。 |
| 捕获阶段 | 沿用鼠标所在的单个显示器、本地英文 OCR 和现有权限提示；不新增选区出现前的取消入口。 |
| 选区交互 | 拖拽、移动、缩放和最小工具栏阈值留在 Region；拖拽中或进行中不重复提交。 |
| 首次提交 | 发起时读取默认引擎及模型，裁剪并执行本地 OCR，再沿既有 Translator 路径翻译。 |
| OCR 缓存 | 仅选区坐标完全相同才复用裁剪图和识别文本；成功识别后即缓存，翻译失败不清空。 |
| 普通重试 | 翻译或开窗失败后，同一选区复用 OCR 和上次选定的 provider/完整 Model 快照，再次翻译。 |
| 换引擎重试 | 使用所选 provider/模型，不写默认设置；历史记录该次实际使用的引擎。 |
| 重新拖拽 | 清除错误及临时重试引擎；即使最终回到相同坐标，下一次也重新读取默认引擎。相同坐标仍可复用 OCR。 |
| 裁剪或 OCR 失败 | 保留选区、显示既有重试提示；没有成功 OCR 缓存时，下次按默认引擎重新处理。 |
| 阅读浮层开窗失败 | 不写历史、不关闭选区，保留 OCR 与重试目标。重试仍重新翻译，不新增译文缓存或单独的“重试开窗”。 |
| 成功交接 | 在同一次同步 GPUI 更新中，先成功创建阅读浮层，再发起一次历史写入，最后关闭选区。 |
| 取消 | Esc 与取消按钮共用会话入口，先失效任务和释放取消句柄，再移除选区。后续结果不得开窗或写历史。 |
| 已打开的阅读浮层 | 保持独立；关闭原选区或开始新截图不回滚已经交接成功的浮层。 |
| 主窗口关闭 | 保持现有隐藏/最小化行为，不关闭截图窗口、不取消截图任务，也不主动唤回主窗口。 |

截图重试目前保存完整 Model 快照，与主窗口请求按固定模型 ID 重新读取元数据
的规则不同。本轮不统一两者，也不复用带有输入法、防抖和双模式缓存的 Requests。

取消指停止等待和拒收完成，不承诺中断已经执行的原生 OCR。后台工作仍可持有
必要的 Capture Arc，完成后自然释放临时文件。历史写入仍异步执行；上述顺序
指发起写入，不要求历史文件落盘后才关闭选区。

## 建议的 module、interface 与 seam

继续深化 crates/app/src/screenshot.rs。Region 保留几何、绘制、键鼠交互与
布局；会话拥有任务、识别缓存、重试目标、处理阶段、错误和交接资格。

会话 interface 以交互意图和只读状态为主，预期形状如下，具体 Rust 名称可调整：

```text
start(services, cx)
focus_if_active(cx) -> bool
session.submit(valid_rect, cx)
session.retry(valid_rect, selected_target, cx)
session.selection_changed(cx)
session.cancel(window, cx)
session.state() -> read-only view of stage / error / retry availability
session.capture() -> shared capture for painting
```

Region 不再自行拼接识别、翻译、开窗、历史或清理顺序；retry 在内部发起，
cancel 在内部完成失效与关窗。selection_changed 只清除已定义的错误/重试选择，
不学习拖拽几何或工具栏最小尺寸。进行中修改和重复提交仍有会话级门禁，不能
只依赖按钮禁用。状态只读，不暴露任务、缓存和重试字段的独立写入口。

每个选区拥有自己的会话，异步回调仅持弱引用，并校验当前尝试资格。选区释放
应释放会话及其任务；没有强引用环，旧会话清理不得清除后来启动的新会话。
capture admission 与选区任务的内部表示可以不同，但均属于 screenshot module，
调用方只通过 start/focus 进入，不自行设置 Capturing/Selecting。

OCR 与翻译的执行 adapter 留在 module implementation 内，沿用 GPUI 后台
执行器、现有 Tokio runtime、Capture 和 Translator。只在真实异步工作需要
受控测试的 seam 提供局部闭包或等价的内部替代，不增加公开 trait 层次、
通用调度框架、事件/效果解释器或独立窗口 seam。

窗口仍由截图 module 内部直接调用 GPUI。成功/失败的交接规则应由同一段
implementation 负责；测试不能另写一份“先 open 再 record 再 close”的流程。
若需要受控的开窗失败，只在 module 内的实际交接处替代开窗结果，同时另外
验证真实 GPUI 调用接合，不能用该替代声称验证了原生窗口。

任务释放可能取消正在执行的回调，因此成功交接与错误状态更新须在同次同步
更新内完成；释放自身后不得再 await 才写历史或关闭选区。

这里的 leverage 来自按钮、Enter、换引擎重试和取消共用完整约束；locality
来自一处维护任务与交接。若删掉这个 deep module，同样的顺序知识会重新散回
多个 Region 事件入口。

## 清理计划与测试顺序

1. 保留并运行现有 screenshot、region、popup 与平台裁剪/OCR 测试作为基线。
   在修改生产实现前，补齐同坐标重试、拖拽后恢复默认、开窗失败后重新翻译和
   模型快照等缺失表征；不能因旧代码没有会话测试而把旧实现称为已验证。
2. 先写会话 interface 的目标回归，再收拢任务/缓存/重试状态。缺失 interface
   可以先不能编译，但测试必须驱动生产会话，不能复制 Region 的异步时序。
3. 将识别、翻译和结果接纳移入截图 module，由同一个会话拥有生命周期；
   取消入口统一失效任务。保留原生 OCR 可能继续执行的释放契约。
4. 归拢阅读开窗、历史发起和选区关闭。保留失败的缓存与选区，拒绝迟到和
   重复完成；核对阅读浮层对裁剪图的所有权与选区全图的释放。
5. 接入 Region 按钮/快捷键/拖拽和已有全局触发入口，删除其重复状态与处理
   流程；以新 interface 场景回归替代被收拢 helper 的重复测试。
6. 独立只读审阅后，运行定向测试、工作区测试、fmt、严格 Clippy（含类型
   检查）、构建及 diff 检查；另验证真实 GPUI 的任务和窗口接合。

核心回归：

- 按钮与快捷键不重复捕获，正在选择时激活原窗口，旧选区释放不影响新会话。
- OCR 中取消：即使原生工作稍后返回，也不开始翻译、不打开阅读、不写历史。
- 翻译中取消：释放真实 Tokio 取消句柄，迟到成功/失败均不改变新会话。
- 裁剪/OCR 失败保留选区；同坐标翻译重试只识别一次，换引擎不改变默认设置。
- 拖拽后即使回到相同坐标，也恢复默认引擎；坐标变化必须重新裁剪及识别。
- 开窗失败保留选区与 OCR，无历史；重试重新翻译，成功后按实际引擎交接一次。
- 重复完成和旧尝试完成不重复开窗、不重复写历史；取消不回滚已经成功打开的浮层。
- 成功顺序为 open → schedule history → close selection；图片所有权转移后
  阅读仍可切换原图，关闭最后持有者后临时文件释放。
- 保留既有多显示器坐标、Retina 裁剪、阅读布局、原图失败回退和阅读位置。

受控测试需区分状态规则、真实任务取消及真实窗口：Task::ready 不能证明取消
或原生关窗；局部开窗替代不能证明焦点和窗口销毁。实际原生验收不可运行时，
在结果中单独报告缺口，不沿用前两轮的通过记录。

## 文件与决策记录

预计主要修改 screenshot.rs、region.rs；main.rs 和 popup.rs 只适配截图
interface。若为测试或可读性拆分文件，保持为截图 module 的内部实现，不增加
跨模块协议。平台 Capture 的裁剪、OCR、坐标与 TempDir 实现继续沿用。

ADR 0001 的本地 OCR、ADR 0003 的会话交接与“无独立窗口 seam”、ADR 0007/0008
的 GPUI 分工继续成立。ADR 0003 的 query/localStorage、JavaScript 取消和
“关闭主窗口即销毁所有窗口”描述属于旧实现；实施时增加简短 GPUI 迁移说明，
避免按旧实现改回当前隐藏主窗口行为。无需新增领域术语或重议 ADR。

不新增依赖，不改变引擎、密钥、翻译方向、配置或历史 schema、窗口外观与快捷键。
复用既有 release/arm64 缓存，不创建第二个 target 或 debug profile；原生验收
使用隔离数据和小型临时图片，不覆盖用户应用或数据。

## 审阅记录

现状已由主 agent 与全新上下文的只读 explore 分别核对；未复现窗口故障，
本候选依据是完整交接的 locality 与验证缺口，不声称修复已确认的线上问题。
计划由主 agent 编写，另经独立只读 reviewer 审阅，无阻塞项。审阅确认完整模型
快照、拖拽后恢复默认、同坐标 OCR 复用及开窗失败后重新翻译均与当前实现一致。
实施须重点验证弱引用与任务所有权、成功及失败回调释放自身后的同步完成、旧会话
清理不影响新会话；受控开窗替代不能替代原生窗口验收。
用户已确认本轮设计。

## 实施结果

- screenshot.rs 的 Activity 只管理捕获准入与当前选区窗口；每个 Region 独占一个
  Selection Entity。释放 Selection 时先取消工作，再按所属窗口清理 Activity，
  旧会话不能清理新会话的准入状态。
- screenshot/session.rs 是截图 module 的私有实现，集中拥有尝试标识、处理阶段、
  GPUI 完成任务、Tokio 取消句柄、OCR 缓存、完整模型快照和重试状态。生产与
  场景测试使用同一个 finish/cancel 实现，交接不再由 Region 拼接。
- screenshot.rs 保留实际裁剪、OCR、翻译和 GPUI 调用。异步回调持有原始
  Selection 的弱引用，且每阶段核对尝试资格；OCR 接纳与 Tokio 任务启动、
  安装取消句柄在同次同步更新内完成。
- region.rs 保留几何、绘制、图片缓存及键鼠交互，通过 submit/retry/
  selection_changed/cancel 和只读状态使用会话。main.rs 只适配 Activity 类型；
  popup、core、platform 与依赖未修改。ADR 0003 增加 GPUI 迁移说明。

实现完成后，由未参与源码修改的独立 reviewer 只读审阅最终生命周期与接入，
未发现可确认缺陷或阻塞项。审阅核对了原始弱 Entity 回调、on_release 与窗口
归属清理、无强引用环、Region 无重复业务状态，以及失败保留与同步交接规则。
计划编写、实现和独立审阅保持分离；完整检查与烟测由主 agent 收尾。

## 验证记录

修改生产代码前补充并运行了完整模型快照及拖拽后读取当前默认引擎的两项
表征测试：工作区 128 项通过、4 项忽略。随后先写会话 interface 场景，
再实现收拢；旧 helper 的独有断言已迁移到会话场景。

完成后的验证全部复用既有 release/arm64 缓存：

```text
cargo test --workspace --locked --offline --release --target aarch64-apple-darwin
cargo clippy --workspace --all-targets --locked --offline --release --target aarch64-apple-darwin --no-deps -- -D warnings
cargo build -p fanyifanyi --locked --offline --release --target aarch64-apple-darwin
cargo fmt --all -- --check
git diff --check
```

工作区结果为 136 项通过、0 失败、4 项忽略：core 57/3、platform 26/0、
app 53/1（通过/忽略）。14 项截图定向测试包含 11 项生命周期场景、1 项
准入归属清理和 2 项阅读布局；生命周期场景覆盖取消与迟到/重复结果、识别失败、
同坐标缓存、拖拽/换坐标、模型快照、换引擎历史、开窗失败后重新翻译及图片
所有权。取消测试使用真实运行中的 Tokio 任务。平台真实 Vision OCR 与 Retina
裁剪/临时文件释放测试通过。4 项忽略仍是原有的外网翻译和签名发布包测试。

严格 Clippy、构建、fmt 和 diff 检查通过。Cargo 仍提示已有第三方依赖
block 0.1.6 与 proc-macro-error2 2.0.1 的 future-compatibility 通知，
本轮未改变依赖。

另进行了两个独立的临时 GPUI 可执行烟测，均通过：

1. 真实 Entity 与 GPUI Task 通过受控完成信号驱动实际 Lifecycle，验证显式
   取消、Entity 释放会终止等待任务；识别失败、翻译失败、开窗失败与成功
   交接在释放自身完成任务后，仍完成同次同步更新。检查同坐标 OCR 复用及
   open → history → close 顺序。该烟测没有创建原生窗口。
2. 使用实际 screenshot::open(None, text, cx) 创建原生阅读窗口，并在实际
   Lifecycle 交接回调中关闭一个隐藏的测试选区窗口；随后确认选区已移除、
   阅读窗口仍保存译文，最后确认阅读窗口关闭且无剩余窗口。history 回调仅
   校验内容与顺序，没有写入用户历史。此项覆盖无原图的阅读入口，未执行
   实际 Capture/OCR/翻译管线。

烟测没有调用生产启动流程、读取用户截图或配置、注册快捷键或发送网络请求。
临时 examples 源码及本轮烟测二进制已移除；小型验收代码与输出只保留在
被忽略的 target/screenshot-session-smoke/，未新增测试依赖或持久化窗口 seam。

剩余验收边界：未人工执行截图拖拽、全局快捷键/焦点、多显示器原生窗口交互、
完整截图翻译与阅读原图切换。已有几何/布局/真实裁剪/OCR 回归及上述烟测分别
覆盖各自边界，不能据此声称这些完整交互已通过人工验收。
