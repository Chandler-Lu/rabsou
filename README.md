# <img src="app/src-tauri/icons/icon.svg" width="40" height="40" alt=""> 兔搜（RabSou）

**简体中文** · [English](README-EN.md) · [日本語](README-JP.md)


兔搜是一款面向 macOS 和 Windows 的本地全文搜索工具。把分散在不同文件夹、移动硬盘和网络盘里的资料放进同一个项目，就能同时搜索文件名和正文。

比如，你记得某份报告讨论过“高温下的电解液”，却想不起文件名。输入 `高温 电解液`，把文件类型限定为 PDF，选中结果后点击「原页」，就能看到命中位置。下方截图使用演示资料。

![搜索“高温 电解液”并筛选 PDF，左栏显示结果分布，中栏列出 6 份文件，右栏在报告原页高亮两个关键词](assets/screenshots/search-pdf.png)

## 第一次搜索

第一次打开兔搜时，点击「先用示例资料试试」，输入 `高温 电解液`，按 F3 跳到下一处，再按 Enter 打开原文。示例项目有六份自写的中文资料，可以在项目管理中删除。已有项目的用户可从「设置 → 工具与关于 → 重新开始引导」进入。

使用自己的文件夹时，按下面的步骤操作。

1. **新建项目**。给项目起个名字。
2. **添加文件夹**。从文件管理器多选，或粘贴多个完整路径，每行一个。
3. **输入关键词**。底栏显示索引进度，可以暂停和继续。首轮优先提取已有文字，遇到图片或扫描页时，完成后再询问是否「深度解析」。
4. **查看原文**。用 ↑ 和 ↓ 选择结果，按 F3 或 Shift + F3 跳到下一处或上一处命中，按 Enter 打开原文件。按 ⌘ + F 或 Ctrl + F 回到搜索框。

<img src="assets/screenshots/projects.png" width="650" alt="项目管理窗口中，“电池材料研究”同时索引了本机、移动硬盘和网络盘上的四个文件夹">

## 搜索示例

| 想找什么 | 输入 | 搜索选项 |
| --- | --- | --- |
| 同时包含两个词，顺序不限，可以分散在文件名和正文中 | `高温 电解液` | 默认 |
| 包含任意一个词 | `报价单 OR 询价单` | 默认，`OR` 需大写 |
| 包含指定英文短语，排除草稿 | `"annual report" -草稿` | 默认 |
| 文件名以“预算”开头的 Excel 工作簿 | `预算*.xlsx` | 仅文件名 |
| 同行相距不超过 3 个单位，顺序不限 | `高温 NEAR/3 电解液` | 默认，`NEAR` 需大写 |
| 用拼音查找文件名里的“高温” | `gaowen` | 近似 |
| 同一行里先出现“高温”，再出现“电解液” | `高温.*电解液` | 正则表达式 |
| 两个词顺序固定，允许中间换行 | `(?s)高温.*电解液` | 正则表达式 |

开启正则后，整段输入按一条表达式处理，文件名和正文分别匹配。还可以勾选「全词」「区分大小写」，按文件夹、扩展名、修改时间或大小筛选，再按匹配度、大小、时间或类型排序。

近邻距离按两个词之间的内容计算。一个汉字算一个单位，连续的字母或数字算一个单位，标点和空白跳过。例如“高温（60 ℃）下的电解液”中间有“60”“下”“的”三个单位。省略 `/3` 时使用设置里的默认距离，初始为 10。

## 搜索结果与键盘操作

普通搜索命中很多文件时，兔搜会先排好前 500 条，再统计总数和分布。此时可以翻页、预览、打开原文或发起导出。导出会等统计结束再写入全部结果。多词搜索中，出现较少的词权重更高，结果顺序可能与 v0.7 略有不同。

| 按键 | 操作 |
| --- | --- |
| F6、Shift + F6 | 在搜索框、分布栏、结果、预览和底栏间前进或后退 |
| Home、End、PageUp、PageDown | 在结果列表中跳到首尾或翻页 |
| Shift + F10、⌘ + . | 打开选中结果的更多操作 |
| Shift + 方向键 | 在预览正文中选择摘录。没有选区时，加入证据包会取当前命中所在段落 |
| Alt + ↑、Alt + ↓ | 在证据包的排序手柄上移动摘录 |
| ? | 在输入框外打开快捷键一览，也可从「设置 → 工具与关于」查看 |

## 整理和复用结果

- 点击空搜索框或按 ↓ 可以重跑保存的搜索和最近 10 条记录。
- 点击「在结果中再搜」，输入下一组条件。每层可以分别使用正则、仅文件名和筛选。
- 点击「分栏」可分别开关左侧分布栏和右侧预览栏，默认两栏都显示。
- 在分布栏底部勾选「隐藏重复」，命中段落高度相似时只显示最近修改的文件。
- 勾选「近似」可补充拼写相近的英文词、文件名全拼或首字母匹配，结果排在精确命中之后。可在「设置 → 检索与问答」编辑、导入和导出同义词表，回到搜索框勾选「同义词」。正则模式下两项均停用。
- 点击「导出」，按当前顺序保存 CSV 或 XLSX。
- 点击列表末尾或空结果页的诊断入口，选择或拖入文件，逐步检查排除规则、解析、筛选和匹配情况。

### 临时检索

将文件夹拖入主窗口，或从项目菜单选择「临时搜索文件夹…」。可先按文件名查找，正文解析后陆续出现命中。临时搜索最多保留最近修改的 20,000 个文件，规范文本上限为 1 GB，图片和扫描页跳过文字识别。退出后缓存释放，查询不记入历史。常用文件夹可转为项目。

## 能搜哪些文件

| 文件类型 | 可以查看的内容 |
| --- | --- |
| PDF | 提取已有文字，整理版面换行。在文本和原页之间切换，查看高亮、翻页和缩放 |
| Word | 搜索 DOCX、DOCM、DOTX、DOTM 中的段落和表格 |
| Excel | 搜索 XLSX、XLSM、XLTX、XLTM、XLSB 中的内容，查看工作表和单元格地址 |
| PowerPoint | 搜索 PPTX、PPTM、POTX、POTM、PPSX、PPSM 中的幻灯片文字和备注 |
| iWork | 搜索 Pages 正文、Numbers 文字单元格与 Keynote 幻灯片文字 |
| 开放文档 | 搜索 ODT、OTT 的段落和标题，ODS、OTS 的单元格，ODP、OTP 的幻灯片和备注 |
| 笔记与思维导图 | Jupyter Notebook 的代码、文字和纯文本输出，每个单元最多 64 KiB。XMind 8 和新版 XMind 的主题、备注、标签 |
| 电子书与帮助 | MOBI、AZW、AZW3 的未压缩或 PalmDOC 正文及 CHM 内的 HTML 页面（加密书提示需要密码） |
| 文本、代码、网页与邮件 | 支持 TXT、Markdown、CSV、JSON、日志、常见源代码、HTML、RTF、EML 和 EPUB |
| 图片与扫描件 | 识别 PNG、JPEG、TIFF、BMP、WebP、HEIC、HEIF、HIF 主图和扫描 PDF 中的文字，可对照原图或原页 |
| 旧版 Office、WPS 和 OFD | 尽量提取 DOC、XLS、PPT、WPS、ET、DPS、WPT、ETT、DPT、OFD 中的文字 |

### 功能说明
**设置 → 检索与问答 → 格式** 可查看当前项目未识别的扩展名，按文件数排列。比如把 .nfo 设为文本，或将 .log 设为忽略。映射对所有项目生效，保存后触发重新扫描，原文件保留。

**HEIC 和 HEIF** 使用系统解码器。在 Windows 上遇到缺少解码器的提示时，请从微软应用商店安装「HEIF 图像扩展」和「HEVC 视频扩展」，再重试失败文件。

**ZIP 和 7z** 默认只搜索压缩包名。在「管理项目」中点开文件夹，勾选「搜索压缩包内的文件」即可索引包内正文，最多展开三层。

**Office 内嵌图片**默认关闭。在「管理项目」中点开文件夹，勾选「搜索文档内嵌图片中的文字」，即可检索 Word、Excel 和 PowerPoint 图片中的文字。正文先进入索引，图片文字在后台补充。底栏可以查看进度、暂停或继续图片识别。重启后会复用已经保存的结果。关闭后，索引更新时会移除图片文字，保留文档正文。

**图片、扫描件和 Office 内嵌图片**可用本地 OCR。首次识别时，兔搜会从 GitHub 自动下载缺少的模型文件。在「接口设置 → 图片与 PDF」中，本地模型排在服务列表最前，未安装的模型置灰。两类图片都选本地识别时共用同一个模型。模型就绪后可离线识别。选择「不再提示」后，本机所有项目都会关闭首轮深度解析提醒。仍可从底栏「未索引」或「部分索引」手动处理。

识别完成后，搜索 `样品编号`，选中交接单图片，点击「原图」就能看到这几个字在表格中的位置。

![“样品编号”同时命中图片、Word、Excel 和 PDF，右侧在交接单原图中框出对应栏位](assets/screenshots/image-ocr.png)

### 接口说明

在「设置 → 模型与接口 → 接口设置 → 图片与 PDF」中，可分别为「独立图片」（如 PNG、JPEG）和「Office 内嵌图片」选择本地识别模型、百度 OCR、腾讯通用文字识别、DeepSeek 文字识别、OCR.Space 文字识别、通用 HTTP 或视觉大模型。

- [腾讯通用文字识别](https://cloud.tencent.com/document/product/866/34937)采用高精度版，填写腾讯云的 `SecretId` 和 `SecretKey`。
- [DeepSeek 文字识别](https://api-docs.deepseek.com/api/ocr/)填写 `API Key`。独立图片、Office 内嵌图片和整份 PDF 可分别保存密钥。整份 PDF [每份限 100 MiB、1,000 页](https://api-docs.deepseek.com/guides/ocr/)。
- [OCR.Space 文字识别](https://ocr.space/ocrapi)填写 API Key，使用 Engine 2 自动识别语言。免费版将「PRO 地址」留空，图片上限为 1 MB，超限时自动等比缩小。整份 PDF 限 1 MB、3 页，超限时可改选「扫描页使用图片 OCR」。PRO 用户可填服务商分配的 HTTPS 识别地址。

## 智能搜索与资料问答

在「设置 → 模型与接口 → 接口设置」中填写服务地址和密钥。可点击「获取模型」或手动填写模型名，再「保存并测试」。对话模型兼容 Chat Completions 和 Responses，向量模型使用 Embeddings 接口。服务商可能按用量收费。

| 功能 | 使用方式 | 发给所选服务的内容 |
| --- | --- | --- |
| 智能找文件 | 点击后可把“上个月改过的演示文稿，排除初稿”转成筛选条件。搜 `battery` 会同时找“电池”，搜 `dsth` 还会按拼音首字母查找当前项目中的中文名，并根据命中内容补搜全称。可编辑或撤销 | 常用对译在本机完成。按外发设置可发送问题和日期，核对缩写时可发送缩写和最多 4 段命中原文 |
| 资料问答 | 有搜索结果时直接总结命中的文件。没有结果时，先把问题转换成检索条件，在当前项目中查找依据。点击出处编号可核对原文 | 问题和获准发送的相关段落 |
| 文件夹向量化 | 为指定文件夹启用语义检索，让问答同时查找关键词和意思相近的段落。可暂停或停用 | 选择本地模型时，正文和问题在本机计算向量。选择外部向量接口时，会分批发送文件夹中已有和后续更新的可检索正文，检索时发送查询 |
| 总结此文件 | 右键单份搜索结果，或在预览栏开始总结。超过 20 万字时先选范围 | 将所选范围的全文分段发给对话服务，长文另发要点和编号进行合并 |
| 对比文件 | 从搜索结果选择两份文件，查看相同点、差异和各自独有的内容。点击 A、B 编号回到两侧原文 | 将两份文件所选范围的全文分段发给对话服务，再发送两组要点进行对比 |

例如，输入“找出 11 月修改过的高温复测 Word 文档，排除初稿”，点击「智能找文件」。转换后可以直接修改关键词、文件类型和日期范围。

![智能找文件将原句转成“高温 复测 -初稿”，限定 DOCX 和 11 月的修改日期，并预览复测纪要](assets/screenshots/smart-search.png)

想核对两组样品的差异，先清空筛选，在搜索框输入问题，再点击「资料问答」。点击回答中的编号，就能查看报告或纪要里的原文。

<img src="assets/screenshots/answers.png" width="650" alt="资料问答对比两组样品的容量保持率，列出 PDF 页码和 Word 段落作为出处">

### 追问、核对与保存

- **连续追问**。同一窗口最多 10 轮。总结或对比后可继续问，检索范围限于已选资料。追问会使用最近两轮问答、已核实的旧引文和本轮检索到的段落。
- **核对出处**。兔搜在本机逐句检查编号、数值和日期。默认开启「回答后复核出处」，会把回答和引用段落再发给对话服务，可能增加用量。点击编号可查看原文和已核实的引文。
- **复制回答**。每轮回答可复制为 Markdown 或纯文本，保留出处和核对标记。
- **证据包**。在预览中选中文字，或从回答出处、对比结果加入摘录。在底栏打开「证据包」，按文件查看、排序、写备注、回看上下文或删除。



## 让 agent 查资料并引用原文

兔搜随应用提供只读的 MCP 服务，默认关闭。先将应用放到固定位置，为要使用的材料建立项目。

1. 进入兔搜「设置 → 模型与接口 → MCP设置」，勾选「开启 MCP」，在「允许读取的项目」中勾选一个或多个项目。
2. 展开「接入客户端」。使用 [Codex CLI](https://learn.chatgpt.com/docs/extend/mcp?surface=cli) 时复制「Codex 命令」，其他支持 stdio 的客户端可复制「通用 JSON」。
3. 点击兔搜的「保存」，再到终端运行复制的命令，或将 JSON 合并到客户端配置中。重新连接客户端后就可以调用下面三个工具。

**授权范围。** 本机客户端可以读取所选项目下所有已索引的正文，包括后续加入的文件夹。切换首页项目会保留原授权。取消勾选并保存后，原连接立即失去对应项目的访问权。新增授权或项目更名后需重新连接。若客户端使用云端模型，资料可能随对话发给模型服务商。建议为写作单独建一个项目，只加入可以交给客户端的资料。

**暂停访问。** 取消勾选「开启 MCP」并保存，已连接的客户端也会停止获取资料。客户端已取得的内容由客户端管理。退出兔搜后，开启的服务仍可由客户端按需启动，离线磁盘上的资料可以读取上次索引的文字。

接入后可以这样提问。

> 用兔搜查“高温 电解液 -草稿”。对照两份报告，写一段复测结果。逐项核对样品、温度和循环次数，给每个数字标明文件名和页码。缺少依据的地方列为待核实。

| 工具 | 用法 |
| --- | --- |
| `rabsou_search` | 传入 `query`，默认跨所有已授权项目检索，也可用 `project` 指定单个项目名、`exts` 筛选文件类型。共用文件夹的同一文件返回一次，`projects` 列出其所属的已授权项目。按匹配度返回文件相对路径、文件夹编号、正文命中次数、出处编号 `sourceId` 和最多 240 字的摘录。默认返回 5 个文件，最多 20 个。将顶层 `nextOffset` 传入 `offset` 翻页。可用 `modifiedFrom`、`modifiedTo` 按本机修改日期筛选（`YYYY-MM-DD`，含首尾两天），设 `regex` 为 `true` 可用正则表达式 |
| `rabsou_read` | 传入 `sourceId`，可用 `find` 跳到文件中的关键词。将 `passage.offset` 传入 `offset` 从摘录开头扩读，或用 `passage.nextOffset` 续读。默认读 1,600 字，最多 4,000 字。每段都有 `location` 和原文 `text` |
| `rabsou_page_image` | 传入 PDF 的 `sourceId` 和从 1 开始的 `page`，获取原页 PNG、相对路径和页数。`width` 默认 1,200，最大 2,000 像素 |

引用时按 `projects`、`relative` 和 `location` 标出来源。同名文件可用 `rootId` 区分。文件名命中且 `count` 为 0 时，摘录来自文件开头。若 `partial` 为真，索引只覆盖部分内容。索引中的原文版本变化后，请重新搜索取得新的 `sourceId`。

### 本地 HTTP 接口

在「设置 → 模型与接口 → MCP设置」中授权项目，开启「本地 HTTP 接口」后保存。接口默认关闭，仅在兔搜运行时监听本机回环地址。可复制令牌和 curl 示例，用 `GET /v1/projects` 列出项目，用 `POST /v1/search`、`POST /v1/read`、`POST /v1/page` 搜索、读取原文和获取 PDF 页图。请求使用 Bearer 令牌，重新生成后旧令牌立即失效。

## 数据与隐私

- **内容外发**可选「关闭」「每次确认」「自动发送」。全局和文件夹规则取较严格的一项。
- **外部识别**默认每次确认。选择「扫描页使用图片 OCR」时只发送需要识别的页面。为 PDF 选择 DeepSeek 文字识别、OCR.Space 文字识别、[MinerU](https://github.com/opendatalab/MinerU) 或 [UniParser](https://uniparser.dp.tech/) 时，会上传整份文件，包括已有文字的页面。
- **Office 内嵌图片**仅在文件夹开启内嵌图片搜索后参与识别。为内嵌图片选用外部服务后，自动档按需发送图片，手动档先显示来源文档并等待确认，关闭档记录拦截结果。同一张图片在同一引擎下复用识别结果。
- **自动检查更新**默认开启，可在「设置 → 工具与关于」中关闭。兔搜会向 GitHub 查询正式版，在本机比较版本号。发现新版时设置图标会出现提示点，点击设置顶部的新版本提示可查看发布页入口。只提示，不自动下载或安装。也可随时点击「检查更新」。
- **使用系统代理**默认关闭。开启并保存后，外发 API、上传、结果获取、模型下载和更新检查跟随系统代理。本机地址始终直连。
- **搜索历史**默认开启，仅在本机保存最近 100 条。搜索完成后停留 3 秒，或主动查看结果、导出、保存、在结果中再搜时记录。可在「设置 → 检索与问答」中关闭记录，在「管理搜索记录」中清空历史。保存的搜索单独管理。
- **本地索引**包含提取的正文，应用本身不加密索引。API 密钥存放在系统凭据库中。

## 升级与索引体检

**Windows v0.8 升级后反复提示「索引监听已停止」时**，请从系统托盘退出兔搜，将 v0.9 或更高版本的 ZIP 完整解压到新文件夹，启动其中的 `RabSou/rabsou.exe`。保留原有数据目录，兔搜会接续索引升级。无需重新添加项目。

从 v0.7 升级时，兔搜在本机备份个人库，用已保存的正文重建一次搜索索引。重建期间仍能用旧索引搜索，中途退出后可以续建。请为重建预留现有索引大小约三倍的可用空间。空间不足时，按窗口中的提示清理磁盘后重试。

从「设置 → 工具与关于 → 索引体检」检查数据库、索引和文件变化，可以导出脱敏报告。先看涉及的文件数、空间和预计时间，再勾选需要修复的项目。重建原文库需要另行确认，并会重新读取在线文件。命令行用户可运行 `rabsou-cli check`，发现问题时退出码为 2，使用 `--report <文件>` 保存报告。

## 日常使用

- **外观**。在「设置 → 外观」中选择跟随系统、浅色或暗夜。默认主题为松石绿，也可选择海棠红、蜜杏橙、桂花黄、春芽绿、湖水青、晴空蓝或藤萝紫。
- **启动方式**。在「设置」里打开「开机自启」并保存，登录系统后兔搜会自动启动。「静默启动」可单独开启，启动时隐藏主窗口，后台继续索引。
- **持续更新**。文件变化时增量更新索引。启用「关闭窗口后在后台运行」，可用自定义全局快捷键、菜单栏或托盘唤出。
- **离线查找**。移动硬盘或网络盘断开后，仍可搜索上次保存的文字。
- **处理漏搜**。点击底栏「未索引」查看原因，单独重试或「一键重试」所有在线文件。需要重新建立整个项目的索引时，在项目菜单选择「清理缓存并重建」。
- **换电脑**。在设置中导出用密码加密的 `.rabsou` 备份，可选择包含接口密钥、项目路径、保存的搜索和同义词表。搜索历史不进入备份。备份不含原文件、索引和模型文件。请保管好备份密码，遗忘后无法恢复。

## 系统版本与运行库

**数据兼容性**。数据格式从 v1.0 起冻结，后续数据库表结构只允许追加。

| 系统 | 版本与处理器 | 运行库 |
| --- | --- | --- |
| macOS | macOS 15.0 Sequoia 及以上，限 Apple 芯片（arm64） | 界面使用系统自带的 WebKit，无需另装运行库 |
| Windows | Windows 11，x64（Intel 或 AMD） | 界面需要 [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/#download-section)，Windows 11 通常已预装。本地 OCR 和向量模型还需要 [Microsoft Visual C++ v14 运行库（x64）](https://learn.microsoft.com/zh-cn/cpp/windows/latest-supported-vc-redist) |

## 开源致谢

感谢以下开源项目的作者、维护者和贡献者，也感谢提供模型、字典和公开测试资料的社区。

| 功能 | 项目与贡献 |
| --- | --- |
| 桌面界面 | [Tauri](https://github.com/tauri-apps/tauri) 连接 Rust 和前端，[Vue](https://github.com/vuejs/core) 与 [Pinia](https://github.com/vuejs/pinia) 构建界面和管理状态，[TanStack Virtual](https://github.com/TanStack/virtual) 按需渲染长列表，[global-hotkey](https://github.com/tauri-apps/global-hotkey) 支持全局快捷键 |
| 全文检索 | [Tantivy](https://github.com/quickwit-oss/tantivy) 建立全文索引，[regex 与 regex-syntax](https://github.com/rust-lang/regex) 解析查询、核对原文，[Rayon](https://github.com/rayon-rs/rayon) 并行处理候选文件 |
| 中文与拼音 | [Unicode 字符数据库](https://www.unicode.org/ucd/) 和 [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) 用于字符规范化。[rust-pinyin](https://github.com/mozillazg/rust-pinyin) 和 [pinyin-data](https://github.com/mozillazg/pinyin-data) 支持按全拼或首字母查找文件名。[tantivy-fst](https://docs.rs/tantivy-fst/latest/tantivy_fst/) 帮助「智能找文件」按拼音首字母筛选可能命中的文档 |
| 文件扫描与更新 | [glob](https://github.com/rust-lang/glob) 匹配排除规则，[notify](https://github.com/notify-rs/notify) 监听文件变化，[BLAKE3](https://github.com/BLAKE3-team/BLAKE3) 计算文件内容摘要 |
| 本地存储 | [SQLite](https://sqlite.org/) 和 [rusqlite](https://github.com/rusqlite/rusqlite) 保存文件信息、正文和原文位置，[Zstandard](https://github.com/meta/zstd) 与 [zstd-rs](https://github.com/gyscos/zstd-rs) 压缩正文和位置数据 |
| PDF 提取与预览 | [PDFium](https://pdfium.googlesource.com/pdfium/) 与 [pdfium-render](https://github.com/ajrcarey/pdfium-render) 读取文字坐标、渲染原页。感谢 [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) 与 [pypdfium2](https://github.com/pypdfium2-team/pypdfium2) 提供预编译库和测试工具 |
| 文档与邮件 | [office_oxide](https://github.com/yfedoseev/office_oxide) 解析 Office 文档，[zip](https://github.com/zip-rs/zip2) 和 [quick-xml](https://github.com/tafia/quick-xml) 读取 EPUB 和 OFD，[html5ever](https://github.com/servo/html5ever)、[mail-parser](https://github.com/stalwartlabs/mail-parser) 和 [encoding_rs](https://github.com/hsivonen/encoding_rs) 分别处理网页、邮件和字符编码 |
| 电子书与帮助 | [mobi](https://github.com/vv9k/mobi-rs) 读取电子书记录与编码，[lzxd](https://github.com/Lonami/lzxd) 解压 CHM 数据块 |
| iWork | [snap](https://github.com/BurntSushi/rust-snappy) 解压 IWA 部件 |
| 压缩包 | [zip](https://github.com/zip-rs/zip2) 读取 ZIP，[sevenz-rust2](https://github.com/hasenbanck/sevenz-rust2) 按压缩块顺序读取 7z |
| 图片与本地 OCR | [image](https://github.com/image-rs/image) 与 [image-webp](https://github.com/image-rs/image-webp) 处理图像。兔搜通过 [oar-ocr](https://github.com/GreatV/oar-ocr)、[ort](https://github.com/pykeio/ort) 和 [ONNX Runtime](https://github.com/microsoft/onnxruntime) 在本机运行 [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) 的 PP-OCRv6 模型。ONNX 模型和字典来自 [oar-ocr 发布资源](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0)，兔搜用 [sha2](https://github.com/RustCrypto/hashes/tree/master/sha2) 校验文件摘要 |
| Excel 导出 | [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter) 将搜索结果和检索条件分别写入同一工作簿的两张表 |
| 进程通信与 MCP | [Serde](https://github.com/serde-rs/serde) 和 [rmp-serde](https://github.com/3Hren/msgpack-rust) 编解码进程间的 MessagePack 消息，[serde_json](https://github.com/serde-rs/json) 读写 MCP 请求和响应 |
| 外部接口与更新检查 | [reqwest](https://github.com/seanmonstar/reqwest) 处理接口请求、模型下载和更新检查，[semver](https://github.com/dtolnay/semver) 在本机比较版本号 |
| 密钥与备份 | 兔搜通过 [security-framework](https://github.com/kornelski/rust-security-framework) 访问 macOS 钥匙串，通过 [keyring](https://github.com/open-source-cooperative/keyring-rs) 访问 Windows 凭据管理器。[ring](https://github.com/briansmith/ring) 加密和解密设置备份，[zeroize](https://github.com/RustCrypto/utils/tree/master/zeroize) 在使用后清除临时密钥 |

兔搜采用 [AGPL-3.0-only](LICENSE)。[Unicode 数据许可](crates/text/UNICODE-LICENSE.txt)和[拼音数据许可](crates/index/PINYIN-LICENSE.txt)随源码和发布包提供。

发布包另附 [PDFium 相关许可](https://github.com/pypdfium2-team/pypdfium2/tree/main/LICENSES)、[ONNX Runtime 许可](https://github.com/microsoft/onnxruntime/blob/main/LICENSE)及其[第三方声明](https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt)。Windows 版静态链接了 [LLVM 的 libunwind](https://github.com/llvm/llvm-project/tree/main/libunwind)，随包附带 `LLVM-LICENSE.txt`。
