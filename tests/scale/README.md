# 兔搜规模基准

在仓库根目录执行。内置样本按固定种子生成，单独跑小规模可把 1000000 改成 1000。

```sh
cargo run --release --locked -p rabsou-cli -- bench --scale 1000000 --json
```

测试在临时目录按每批 1,000 份写入文件清单和正文，完成后清理。可在命令末尾加 `--data <临时目录的父目录>` 指定空间充足的磁盘。每个编号对应一行文件和一份正文。建库时间包含生成、规范化、压缩、SQLite 写入和三字索引。文件系统扫描和格式解析另用 `bench <目录>` 测量。

## 对照 v0.7 的公开语料

沿用 M0-2 的两个版本。取 [Kubernetes 中文文档](https://github.com/kubernetes/website/tree/fb6f79ec4d7a599f0f6aee7c707ec3c0f48aa986/content/zh-cn)（CC BY 4.0）和 [MDN 中文文档](https://github.com/mdn/translated-content/tree/24834eaf9b8ed5c6b255e262518ecb580b80685a/files/zh-cn)（CC BY-SA 2.5），分别放在公开语料目录的 `k8s/` 和 `mdn/` 子目录。目录中应有 9,734 个 UTF-8 Markdown 文件。CLI 只在本地读这些样本。以下命令假定公开语料目录是 `target/corpus`。

```sh
cargo run --release --locked -p rabsou-cli -- bench target/corpus --scale 973400 --json
```

对照时在 `v0.8/t1-scale` 的独立工作目录执行同一条命令。该提交保留 v0.7 的查询和存储实现，只增加规模测试入口。当前分支使用 v0.8 的检索和清单。发布验收将两组的文件数都改为 1000000。

按相对路径排序后，用参考实现的种子 88172645463325252 和五行拼接算法放大 100 倍。改用 97340 可对照十倍语料。内置样本是自写的短段落，压缩率与公开语料相差较大。比较版本时须使用同一组输入和相同的文件数。

## 读数

- `bytes` 是规范文本的 UTF-8 总字节数，`index_bytes` 为三字索引目录文件的字节数，`index_ratio` 为两者之比。
- `store_ms` 计至原文库写完，`index_ms` 只计三字索引构建，`build_ms` 是全过程。独立只读进程测引擎打开时间 `open_us`，系统文件缓存可能已热。
- `rss_bytes` 依次记录进程启动、打开引擎、加载文件清单、建立拼音数据后的常驻内存快照。各数值均为进程总量。`memory_bytes` 取最后一次，含分配器保留空间。桌面进程和 WebView 的内存另测。
- `queries` 记录 10 个固定查询的候选数、命中数、前 500 名排定时间的 P95 和五轮完整耗时（微秒）。同一查询的五轮顺序、编号、次数和分数必须一致。v0.7 走正文检索入口，排序完成时首屏才排定。v0.8 走文件检索入口，包含文件名匹配。`ranked_us` 记录每轮首屏排定时间，`verified_at_rank` 记录最后一轮首屏排定时核对过的文件数。正则按最终排序完成计时。整体 `ranked_p95_us` 对普通查询的所有轮次取最近秩 P95，正则和区分大小写的用例另列。
