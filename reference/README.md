# 兔搜：参考实现

两个小程序，用来固定算法和复现技术方案里的数字。只读，不参与构建。代码以 AGPL-3.0-only 授权。

## search_proto：检索核心（Rust）

| 文件 | 内容 |
| --- | --- |
| `src/norm.rs` | 索引规范化：全角半角、大小写折叠、行内空白 |
| `src/query.rs` | 查询语法、圈候选的计划、核对用的正则、全词判定 |
| `src/index.rs` | Tantivy 三字索引、SQLite 原文库、核对与 BM25 |
| `src/main.rs` | 随机比对、性能测试、语义测试用例 |

```bash
git clone --depth 1 --filter=blob:none --sparse https://github.com/kubernetes/website k8s
(cd k8s && git sparse-checkout set content/zh-cn)
git clone --depth 1 --filter=blob:none --sparse https://github.com/mdn/translated-content mdn
(cd mdn && git sparse-checkout set files/zh-cn)
mkdir corpus && cp -r k8s/content/zh-cn corpus/k8s && cp -r mdn/files/zh-cn corpus/mdn

cd search_proto
cargo test --release
cargo run --release -- diff  ../corpus 3000   # 随机查询比对，不一致应为 0
cargo run --release -- bench ../corpus        # 9,734 篇
cargo run --release -- x10   ../corpus        # 放大 10 倍，约需 4 GB 内存
```

与正式实现的差别：只查正文，不合并文件名；一次性返回，不分批；没有增量更新。

## pdf_reflow：PDF 换行整理（Python）

| 文件 | 内容 |
| --- | --- |
| `reflow.py` | 按版面坐标判断换行，输出规范文本 |
| `make_corpus.py` | 由中文 Markdown 生成四种版式的 PDF 和六种 Office 文件，附原文 |
| `evaluate.py` | 计算漏检率和误接率 |

```bash
pip install pypdfium2 python-docx python-pptx openpyxl    # 另需 pandoc、LibreOffice、Chrome
python make_corpus.py ../k8s/content/zh-cn/docs out 30
python evaluate.py out/src out/pdf office gov chrome twocol
python reflow.py 某个文件.pdf
```

与正式实现的差别：只输出文本，没有位置表；没有处理批注、表单文字、乱码页和扫描页；`RADICAL` 对照表只列了常见部首，移植时要补全 U+2E80 到 U+2EFF。

测试语料：Kubernetes 文档为 CC BY 4.0，MDN 文档为 CC BY-SA 2.5。
