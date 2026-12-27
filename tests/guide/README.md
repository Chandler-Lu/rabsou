# 示例资料回归

`python3 tests/guide/generate.py` 仅使用标准库，生成的六份文档固定存放在 `assets/guide/`。源文本与数据均为项目自写的虚构试验记录。

将发行包的 PDFium 放在测试程序旁，运行 `RABSOU_REQUIRE_PDFIUM=1 cargo test -p indexer --test guide`。测试在临时目录创建普通项目，检验六种格式均可直接提取、每份正文包含至少两处“高温”和两处“电解液”、未触发图片识别、六份均可由“高温 电解液”搜到。还会验证共享使用、移除项目、保留编辑与新增文件。

## 引导交互

`app/src/guide.test.ts` 验证步骤推进和文件名建议。Rust 的 `guide_is_local_and_upgrades_remain_quiet` 检查旧项目、恢复进度和备份隔离。`projects` 集成测试验证待解析文件名、正文分批快照和最终检索。

浏览器用例见 `tests/ui/guide.mjs`。在空白的 Playwright 页面先调用 `prepareGuide(page)`，再打开 `tests/ui/prepare.mjs` 准备的临时测试页，调用 `verifyGuide(page, assert)`。用例操作生产界面的焦点、键盘、建议词和命中跳转。目录、检索应答和打开原文操作由测试页模拟，浏览器检查与新用户实机试用分别记录。
