# 示例资料回归

`python3 tests/guide/generate.py` 仅使用标准库，生成的六份文档固定存放在 `assets/guide/`。源文本与数据均为项目自写的虚构试验记录。

将发行包的 PDFium 放在测试程序旁，运行 `RABSOU_REQUIRE_PDFIUM=1 cargo test -p indexer --test guide`。测试在临时目录创建普通项目，检验六种格式均可直接提取、每份正文包含至少两处“高温”和两处“电解液”、未触发图片识别、六份均可由“高温 电解液”搜到。还会验证共享使用、移除项目、保留编辑与新增文件。
