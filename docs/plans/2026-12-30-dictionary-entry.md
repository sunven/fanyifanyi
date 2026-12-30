# 词典 module 保留词条语义

## 已确定的目标

用户选择架构报告中的词典候选，并确认修正由展示文本逆向解析导致的归类错误。
阅读样式、栏目顺序与原有纯文本复制保持兼容；特殊正文按来源字段归类。

- 例如，释义包含“first＋空行＋短语＋换行＋still definition”时，全部内容属于该条释义。
- 正文中的双空格、换段、类栏目标题和类似词性的文字均保留为正文。
- 词性来自响应中的词性字段，不再由正文中的标点和空格推断。
- 查询词语沿用去除首尾空白后的用户输入；原文复制仍保留输入空白。缺省读音和空栏目继续省略。
- 无效行继续跳过；缺失词条显示“没有收录这个词。”；请求或 JSON 失败仍是错误。
- 查词结果仍只在内存中按当前原文缓存，切换模式时复用，查询不写翻译历史。

## 现有摩擦与 deletion test

crates/core/src/engine/dictionary.rs 将响应解释结果编码进中文标题、空行与双空格；
crates/app/src/dictionary.rs 再按同一约定恢复词条。两处共享隐式 interface，
正文也可能被误认为结构。删除中间文本解析，并让阅读直接使用词条，才能增加
depth；只迁移解析代码不会改善 locality。

## 建议的 interface 与职责

词典 module 沿现有 core/app seam 协作：

1. core 解释响应，产生一次查词结果；结果持有可选词条与兼容的纯文本表达。
2. core 的词条明确区分读音、词形、释义、短语、同义词与同根词及各自字段。
3. app 阅读这些字段，沿用现有原生文字绘制、字体、配色、选择与滚动。
4. 复制和普通文字回退读取纯文本表达；它是输出形式，不再用作阅读输入。

预期 interface 形状：

    Translator::dictionary(query) -> Result<DictionaryResult, String>
    DictionaryResult::entry(&self) -> Option<&DictionaryEntry>
    DictionaryResult::plain_text(&self) -> &str

DictionaryResult 由 core 在解释响应时构造，词条和纯文本表达一同生成且不提供
独立修改入口。未收录以成功结果中的缺失词条表示，和请求失败分开。具体字段类型
在实现中按现有内容确定，不引入通用文档树或可插拔解析框架。

Requests.dictionary 保存该查词结果；Requests.result() 继续返回当前模式的
纯文本，供复制、回退与窗口测量使用。完成任务携带区分翻译与词典的结果，
沿现有请求编号和模式检查接纳；模式与完成结果不符时不更新缓存，避免将词条
与文字分两次写入。请求 module 仅
适配结果类型，取消、防抖、临时切换引擎和历史规则沿现有路径执行。

本次 leverage 来自阅读与复制两个已有使用场景；locality 来自一处解释响应。
现有 fetch adapter 保留；测试通过词典 module 的 interface 验证结果，
不增加 fetch seam。

## 清理计划与回归顺序

1. 实现前增加表征测试，用真实 youdao-v4-good.json 固定完整复制文本，
   并覆盖 Unicode、多词查询、缺省字段、无效行和未收录结果。
2. 增加特殊正文的目标回归：空行后出现栏目标题、词组内双空格、类似词性的
   正文和非简单缩写的明确词性。先证明旧文本解析不能表达这些区别。
3. 将响应解释改为结构化词条，并从同一结果生成兼容文本；使用既有 fixture
   验证字段与复制表达一致。保留网络请求构建逻辑。
4. 调整完成结果与内存缓存，覆盖模式切换复用、迟到结果拒收、编辑后清空
   和选定窗格复制。词条与纯文本应属于同一个已接纳结果。
5. 阅读直接使用词条字段，删除 Entry::parse、栏目识别与 word_class
   启发式。保留字面内容转义回归；以语义回归替代被删除解析器的格式测试。
6. 核对普通内容的阅读样式、栏目顺序、长文与窄窗滚动。检查词典与翻译切换
   后显示、复制内容及迟到结果处理。
7. 在 ADR 0005 增补 GPUI 迁移说明，保留隐藏原始响应的决策，并说明 core
   拥有词条解释、app 拥有样式，旧版 Rust command 的 fetch adapter 分工已被
   GPUI 架构替代。词条术语在 GLOSSARY.md 中定义。

## 预计改动文件

- crates/core/src/engine/dictionary.rs：词条解释及纯文本表达。
- crates/core/src/engine.rs、crates/core/src/lib.rs：返回并导出查词结果。
- crates/core/src/engine/tests.rs：复制文本与语义回归。
- crates/app/src/dictionary.rs：字段驱动阅读，删除文本逆向解析。
- crates/app/src/request.rs、crates/app/src/main.rs：结果接纳、缓存与阅读接入。
- GLOSSARY.md、ADR 0005：术语与迁移后的职责说明。

## 验证与限制

先运行词典、请求及复制的定向测试，再运行适用的工作区测试、格式检查、
严格 Clippy 与构建。原生预览使用隔离数据与固定词典内容，不覆盖用户安装。

2026-12-30 架构扫描中的离线应用测试在启动前因缺少 adler2 v2.0.1 缓存退出；
这不是测试通过或测试失败的证据。实施时重新确认构建环境并记录实际结果。
已有计划记载的 Vision OCR 环境失败与词典验证分别报告。

## 当前阶段

计划已完成独立只读审阅，无阻塞项；审阅确认了查询去空白、原文复制保留空白
及完成结果与模式一致后才更新缓存的要求。该审阅不替代实现后的行为验证。

用户已确认完整设计；实现和自动验证已完成，原生视觉验收因锁屏未完成。

## 实施结果（2026-12-30）

- core 返回 DictionaryResult，词条与完整复制文本一同生成，外部只能读取。
  词条明确保存读音、词形、释义、短语、同义词组和同根词组。
- app 直接按字段阅读，已删除 Entry::parse、栏目识别和 word_class 推断。
  字体、配色、栏目顺序和滚动容器沿用现有实现；复制继续读取 plain_text。
- Requests 只接纳身份、当前模式和完成类型均匹配的结果；词典结果不写翻译历史。
  缓存复用、编辑清空、历史恢复、迟到结果和选定窗格复制均有回归覆盖。
- 已更新词条术语与 ADR 0005 的 GPUI 职责说明；未新增依赖。

先为旧实现增加完整 fixture 复制文本和特殊内容的表征测试，四项非联网词典
基线通过。将未修改的旧解析器单独编译后，目标回归明确失败：释义中的“短语”
使一个栏目变成两个。重构后的语义测试已覆盖该问题及空段、双空格、复杂词性、
多词与 Unicode 查询、无效行、缺省字段和未收录结果。

独立只读审阅发现现有 TextView 的 HTML 清理会折叠字段内空白；已使用锁定
gpui-component 0.5.1 的实际 minifier 和 HTML parser，验证阅读编码后的六组
内容逐字往返相等，且字面 HTML 不能创建元素。阅读编码保留空白，不增加代码
字体或专属布局。此处理依赖当前控件的两次解析行为，升级控件时须重新验证。
审阅复核后无阻塞项。

最终验证使用 --locked --offline --release --target aarch64-apple-darwin：

- cargo test --workspace：124 项通过、4 项忽略；包含本次实际通过的 Vision OCR。
  三项在线引擎样本和一项签名发布包验收仍按现有规则忽略。
- cargo clippy --workspace --all-targets --no-deps -- -D warnings：通过。
- cargo build -p fanyifanyi：通过。
- cargo fmt --all -- --check、git diff --check：通过。

Clippy 与构建仍提示第三方 block 0.1.6、proc-macro-error2 2.0.1 的未来 Rust
兼容性通知，不影响本次检查结果；本次未调整依赖。

固定内容的临时原生预览已成功构建并以隔离目录启动。Orca 返回 screen_locked，
无法取得窗口或截图，因此普通词条外观、窄窗折行、选择及实际滚动均不声称已验收。
自有预览进程已停止，临时 example 源码已删除。自动检查日志与文字往返验证源
保存在本地 target/dictionary-entry-preview/，不纳入代码改动。
