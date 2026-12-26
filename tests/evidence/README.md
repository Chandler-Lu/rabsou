# 兔搜 v0.7 证据式问答评测

[离线标注页](annotate.html) 可直接在浏览器打开。[公开题](public.jsonl) 含 100 道中文题、30 道英文题和 20 道无答案候选题。完整集还需 50 道本机题。负责人抽查公开题，并在加入本机资料后复核无答案题。

## 标注本机 PDF 和 Word

1. 在仓库和同步目录之外准备一个资料夹。打开标注页，填问题、语言和检索词。检索词从提问中提炼，用空格隔开。
2. 文件位置从资料夹起算。文件在子目录时写成 `合同/设备采购.docx`。支持含文本的 PDF、DOC、DOCX。粘贴兔搜预览里能回答问题的一段连续原文。保留标点和段落换行。重复出现的原文可填写第几次出现，从 1 开始。
3. 点“保存草稿”并确认下载完成。草稿含原文，下次用“打开草稿”继续。页面在内存里编辑，关闭后依赖已保存的文件恢复。浅绿题号表示表单已填齐，摘录位置还需程序校验。
4. 可按顺序先填几题，运行下方命令校验。每次使用新的输出文件名。程序只读取题中指定的文件，在规范文本中定位原文，输出标注文件。文件内保留问题、检索词、相对路径、规范文本摘要和字节区间，省去摘录。草稿和标注都只留在本机。

以下命令在仓库根目录运行。先编译，再直接执行评测程序，避免构建工具输出参数。示例中的 `PRIVATE` 指向本机资料夹，`WORK` 指向独立的本机工作目录。

```sh
cargo build -p indexer --example evidence
E=target/debug/examples/evidence
PUBLIC=target/t3/source
PRIVATE=../评测资料
WORK=../评测工作
"$E" annotate "$PRIVATE" "$WORK/draft.rabsou-private.json" "$WORK/labels.rabsou-private.json"
```

程序和兔搜沿用相同的运行库。解析 PDF 时把 PDFium 放在评测程序旁，运行本地模型时同样放置 ONNX Runtime。macOS 文件名为 `libpdfium.dylib`、`libonnxruntime.dylib`，Windows 为 `pdfium.dll`、`onnxruntime.dll`。

## 公开资料与复现

[来源清单](sources.json) 记录每份文档的固定版本、原始文件地址、目标文件名和 BLAKE3。原文留在本机。中文沿用项目早期版本，英文选取相同主题。

- [Kubernetes 中英文文档](https://github.com/kubernetes/website/tree/fb6f79ec4d7a599f0f6aee7c707ec3c0f48aa986/content) 由 Kubernetes 贡献者提供，CC BY 4.0。
- [MDN 中文](https://github.com/mdn/translated-content/tree/24834eaf9b8ed5c6b255e262518ecb580b80685a/files/zh-cn) 和 [MDN 英文](https://github.com/mdn/content/tree/e410d71bf40d25c290f03434cc9eb656a3451348/files/en-us) 由 MDN 贡献者提供，文档授权见各仓库。

本机已有 40 份资料时直接运行 `check`。在新环境中，可将上述三个 Git 仓库放在相邻目录，保持仓库名为 `website`、`translated-content`、`content`。下列命令从本地 Git 对象导出原始字节，保留 Markdown 注释、标记和换行。

```sh
python3 - <<'PY'
import json, subprocess
from pathlib import Path
out = Path("target/t3/source")
out.mkdir(parents=True, exist_ok=True)
for item in json.loads(Path("tests/evidence/sources.json").read_text()):
    _, repo, rev, path = item["url"].split("githubusercontent.com/")[1].split("/", 3)
    raw = subprocess.check_output(["git", "-C", "../" + repo, "show", rev + ":" + path])
    (out / item["file"]).write_bytes(raw)
PY
"$E" check "$PUBLIC"
```

每行一题。标准段落 `gold` 指定文件名和规范文本的 UTF-8 字节区间 `[start,end)`。公开题还提供从 1 开始的原始起始行号，方便对照清单中的原文抽查。无答案题的 `gold` 为 `null`。本机题编号为 P001 至 P050。加上以下后缀可在所有评测命令中启用完整集，程序会核对 50 道标注及相应原文。

```sh
"$E" check "$PUBLIC" --private "$PRIVATE" "$WORK/labels.rabsou-private.json"
```

## A1 召回

程序在临时目录建库，结束时清理。关键词由题库固定，公开题每个关键词须出现在问题中。向量输入使用原问题。各组复用兔搜的切块、量化、关键词检索和融合排序。按原文和区间去重后，前 8 段中有一段来自指定文件并完整包含标准区间才算命中。无答案题单独统计。输出按中文、英文和总体分别给出命中数与题数，公开集分母为 100、30 和 130。

```sh
"$E" keywords "$PUBLIC"
"$E" bge "$PUBLIC" target/t1/bge
"$E" bge-plain "$PUBLIC" target/t1/bge
"$E" e5 "$PUBLIC" target/t1/e5
```

模型目录内需有通过内置清单校验的 `model_int8.onnx` 和 `tokenizer.json`。`bge-plain` 去掉提问前缀。两种模型均按内置预设截断至 512 个字元。公开语料仅覆盖所列 40 份文件，结果用于比较当前题集中的设置。

接口基线从本机 JSONL 读取，程序全程离线。按相同语料和检索词运行接口模型后，每道有答案题提供一行最终选段，最多 8 段。每个区间须是现有分块的准确边界。没有召回结果时填空数组。以下为格式示例。

```json
{"id":"ZH001","passages":[{"file":"zh-k01.md","start":458,"end":1147}]}
```

```sh
"$E" rank "$PUBLIC" "$WORK/api.rabsou-private.jsonl"
"$E" bge "$PUBLIC" target/t1/bge "$WORK/api.rabsou-private.jsonl"
"$E" e5 "$PUBLIC" target/t1/e5 "$WORK/api.rabsou-private.jsonl"
```

`relative_ge_90` 为 1 表示本地模型总体命中数达到同一题集接口模型的 90%。接口零命中时该字段为 `null`。正式验收使用完整集和负责人的实际接口结果。

## A3 逐句核对

人工核对时，每个问题填一行，`sentences` 按原句顺序记录系统判定和人工判定。三种取值为 `supported`、`partial`、`unsupported`。只有明确回答“没有找到依据”才填 `abstained: true` 和空句子列表。以下为格式示例。

```jsonl
{"id":"ZH001","abstained":false,"sentences":[{"predicted":"supported","human":"partial"}]}
{"id":"NA001","abstained":true,"sentences":[]}
```

```sh
"$E" grade "$PUBLIC" "$WORK/grades.rabsou-private.jsonl"
```

`precision` 表示系统判为有依据的句子中，人工确认出处正确的比例。`precision_ge_95` 为 1 表示该值达到 95%。`unsupported_recall` 是人工确认无依据的句子中系统标为无依据的比例。分母为零时输出 `null`。另报无答案题的拒答数 `negative_abstained` 和有答案题的拒答数 `missed_answers`。程序拒绝漏题、重复题号和多余字段。

## 排错与测试

程序成功时输出一行统计数字，失败时只给 `error` 和 `row`，退出码为 1。`row` 从 1 起算，0 表示整组或文件级错误。完整集校验中本机题排在 150 道公开题之后。请按下表定位。

| error | 检查项 |
| --- | --- |
| 1 | 命令和参数数量 |
| 2 | 来源清单对应文件的存在性、版本和换行 |
| 3 | 题号、问题重复、语言、检索词与问题长度 |
| 4 | 字节区间或原始行号有误，或段落跨块。请选更短且能独立回答问题的摘录 |
| 5 | 模型文件、运行库或向量计算 |
| 6 | 草稿格式、题数、摘录和出现次数 |
| 7 | 相对路径、文件类型、解析结果和 PDFium。请选有可提取正文的文件 |
| 8 | 原文或指定出现次数未找到。请从预览重新复制 |
| 9 | 原文重复。填写出现次数或补充上下文 |
| 10 | 输出目录、写入权限、文件名冲突或缺少 `.rabsou-private.json` 后缀 |
| 11 | 本机标注不足 50 题、格式错误或资料已变更 |
| 12 | 接口选段题号、区间或数量 |
| 13 | 逐句标记、题号、漏题或拒答状态 |
| 99 | 程序内部错误 |

```sh
cargo test -p indexer --example evidence
python3 tests/evidence/check.py "$E" "$PUBLIC"
```

第二条命令在临时目录生成合成 Word 文档，检查分批保存、全文定位、路径限制、原文变化、完整集合并和错误输出。

## v0.7 功能回归

以下命令在项目根目录运行。模型和 PDFium 动态库沿用上文的放置方式。测试中的服务只在随机端口监听本机回环地址，输入为临时生成的合成文本。测试中核对请求体、引文和记录时，只输出统计及测试状态。

```sh
cargo build -p rabsou-cli -p rabsou --bins
cargo test -p egress --lib evidence_loopback_regression -- --ignored --nocapture
cargo test -p egress --lib both_loopback_sockets_close_and_old_tokens_expire -- --ignored
cargo test -p rabsou-cli --test mcp -- --ignored
cargo test -p rabsou --bin rabsou reopen_after_edit_and_removal -- --ignored
cargo test -p egress --lib off_never_enters_prompt
```

- 五轮对话共 20 组。核实被重新选中的段落、只带旧引文的段落、请求次数、编号和轮次。关闭复核的一轮请求体以 v0.6 对应测试输入为基准，分别比对 Chat Completions 和 Responses 两种协议的字节摘要。
- 10 份长文各含 5 万至 20 万字，按相邻文件循环对比 10 组。模拟服务逐窗检查字数和块号，检查归并与对比请求中是否夹带原文。首批返回后取消另一个任务，统计后续请求数。
- 20 份合成材料各抽取 6 项。覆盖有效金额、日期、文本、错误引文和缺少字段。全部请求数与外发记录数一致才通过。真实回答及抽取值的准确率仍需另行人工评分。
- 证据包使用临时目录和实际索引进程。修改文档使引文移动、移除引文、恢复引文，再删除文件。每次重建检索会话，检查原文位置、状态与保留的摘录。

## 两线程向量测速

在各平台构建同一份程序，分别使用同一批文档。将公开 Markdown 放在一个平面目录，将模型放在另一个目录下的 `bge` 和 `e5` 子目录。示例仅输出计数和时间，正式测速要求输出的来源块至少为 10000。来源不足时程序会循环取样，该结果仅供调试。两个模型先测 512 字元；估算十万块超过一小时才会用更短的长度重试。

```sh
cargo build --locked -p indexer --example embedding_speed
target/debug/examples/embedding_speed target/bench/markdown target/bench/models 10000
```

在 Windows 上用 `target\debug\examples\embedding_speed.exe` 和同目录的 `onnxruntime.dll`。两台机器分别记录处理器、输入上限、来源块数、处理块数、每秒块数和十万块估算时间。评分、测时和人工抽查各保留独立记录。
