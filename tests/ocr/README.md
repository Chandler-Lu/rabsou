# 内嵌图片回归

准备 v0.7 的发行配置命令行工具和一款本地中文字体。Python 测试环境需要 Pillow、python-docx 和 python-pptx。只在临时目录生成自写资料，模型目录下的 `models/pp-ocrv6` 使用已安装的高精度模型，将本机 ONNX Runtime 动态库放到示例程序旁。

```sh
python3 tests/ocr/pictures.py "$TEMP_DOCS" "$FONT"
cargo build --release -p indexer --example check_pictures
target/release/examples/check_pictures "$CLI_07" "$TEMP_DOCS" "$MODEL_DATA"
cargo test -p indexer --test pictures
```

第一条对照逐图调用旧版的 Inspect 和 Render，与新版一次打开的图片流比较。相同输入、相同模型，分别累计解码为 RGB 之前的时间，识别和比较本身另计。省略第三个参数时只比速度、摘要与像素。任一文档的取图耗时超过旧版的 10%、摘要、像素或识别文字发生变化都会触发失败。工作簿测试由 Rust 直接生成，覆盖小图、重复图和文件变化。

## 识别队列

```sh
cargo test -p indexer --test recognition
RABSOU_TEST_MODELS="$MODEL_DATA" cargo test -p indexer --test recognition
cargo run --release -p indexer --example check_body -- "$TEMP_DOCS"
```

默认用真实监听进程和模拟识别应答核对正文先入库、暂停、后续目录扫描、重复图复用和完成后的图片文字检索。设置模型目录并在测试程序旁放好 ONNX Runtime 后，再用高精度模型分别在进度 1 至 5 强制终止进程，读取中断时的检索快照，核验最终复用数。正文基准轮换开关，各预热一次后取 11 次的中位数。计时从启动索引进程到第一次打开可查询快照并搜到对应正文，开启时还会核对部分正文标记。
