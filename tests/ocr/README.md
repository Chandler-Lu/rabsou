# 内嵌图片回归

准备 v0.7 的发行配置命令行工具和一款本地中文字体。Python 测试环境需要 Pillow、python-docx 和 python-pptx。只在临时目录生成自写资料，模型目录下的 `models/pp-ocrv6` 使用已安装的高精度模型，将本机 ONNX Runtime 动态库放到示例程序旁。

```sh
python3 tests/ocr/pictures.py "$TEMP_DOCS" "$FONT"
python3 tests/ocr/containers.py "$TEMP_DOCS"
cargo build --release -p indexer --example check_pictures
target/release/examples/check_pictures "$CLI_07" "$TEMP_DOCS" "$MODEL_DATA"
cargo test -p indexer --test pictures
```

对照程序用同一张自制图片生成 24 图工作簿，在 ODT 和 EPUB 中检查旧版与当前版本的正文和图片清单。两版均只提取这两类富文本文档的正文，图片清单为空。XLSX、PPTX、DOCX 逐图调用旧版的 Inspect 和 Render，与新版一次打开的图片流比较。相同输入、相同模型，分别累计解码为 RGB 之前的时间，识别和比较本身另计。省略第三个参数时只比速度、摘要与像素。任一文档的取图耗时超过旧版的 10%、摘要、像素或识别文字发生变化都会触发失败。工作簿测试由 Rust 直接生成，覆盖小图、重复图和文件变化。

## 识别队列

```sh
cargo test -p indexer --test recognition
RABSOU_TEST_MODELS="$MODEL_DATA" cargo test -p indexer --test recognition
cargo run --release -p indexer --example check_body -- "$TEMP_DOCS"
```

默认用真实监听进程和模拟识别应答核对正文先入库、暂停、后续目录扫描、重复图复用和完成后的图片文字检索。设置模型目录并在测试程序旁放好 ONNX Runtime 后，再用高精度模型分别在进度 1 至 5 强制终止进程，读取中断时的检索快照，核验最终复用数。正文基准轮换开关，各预热一次后取 11 次的中位数。计时从启动索引进程到第一次打开可查询快照并搜到对应正文，开启时还会核对部分正文标记。

## 三种模型组合

将校对文本保存为与 PNG 同名的 UTF-8 文本，图片长边最多 4000 像素。校对内容和模型文件都放在仓库之外的临时目录。测试程序只打印每种组合的整体耗时、四字片段数和召回率。运行示例前准备好与应用同版本的 ONNX Runtime 动态库和两组内置模型。

```sh
cargo test -p ocr --example compare_ocr
cargo build -p ocr --release --example compare_ocr
python3 tests/ocr/synthetic.py "$SYNTHETIC" "$FONT"
target/release/examples/compare_ocr "$MODEL_DATA" "$SYNTHETIC"
target/release/examples/compare_ocr "$MODEL_DATA" "$REVIEWED_SCREENSHOTS"
```

每组预热一次，按相同顺序读取图片。计时从已解码 RGB 开始，覆盖检测和识别。每张图去除空白字符，按 Unicode 字符滑动统计校对文本的连续四字片段。预测结果和校对结果中某片段的重复次数取较小值。全组命中次数之和除以校对片段总数得到召回率。混合模型的相对召回为混合命中次数除以高精度命中次数。

自制文字页覆盖 12、16、22、30 像素字号以及明暗两种背景。启用混合组合需另行核对 30 至 50 张脱敏真实截图，相对召回达到 99% 后再评估。本程序独立于产品，运行后模型设置保持原值。
