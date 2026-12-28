# <img src="app/src-tauri/icons/icon.svg" width="40" height="40" alt=""> RabSou

[简体中文](README.md) · **English** · [日本語](README-JP.md)

RabSou is a local full-text search app for macOS and Windows. Group folders from your computer, external drives, and network drives into a project to search file names and contents together.

Suppose you remember reading a report about electrolytes at high temperatures but can’t recall its name. Search for `temperature electrolyte`, filter by PDF, select a result, and click **Page** to see the matches on the original page. The screenshots show sample files and simulated results.

![Search results for temperature electrolyte filtered to PDFs. The left panel shows a breakdown, the middle lists six files, and the right highlights both terms on the original page.](assets/screenshots/en/search-pdf.png)

## Your first search

Choose **Try sample files first** to try six built-in Chinese documents. Search for `高温 电解液`, press F3 to jump to the next match, then press Enter to open the original. To repeat the tour, go to **Settings → Tools and about → Restart tour**.

To search your own folders, follow these steps.

1. **Create a project.** Give the project a name.
2. **Add folders.** Select multiple folders in the file picker or paste their full paths, one per line.
3. **Enter keywords.** The status bar shows indexing progress and lets you pause or resume. RabSou extracts existing text first. If it finds images or scanned pages, it offers to **Run OCR** when the first pass finishes.
4. **Check the original.** Use ↑ and ↓ to select a result. Press F3 for the next match, Shift + F3 for the previous one, or Enter to open the file. Press ⌘ + F or Ctrl + F to return to the search box.

<img src="assets/screenshots/en/projects.png" width="650" alt="The Battery Materials project indexes four folders across the computer, an external drive, and a network drive.">

## Search examples

| Find | Query | Option |
| --- | --- | --- |
| Both terms in any order, even if one is in the file name and the other in the contents | `temperature electrolyte` | Default |
| Either term | `quote OR inquiry` | Default, uppercase `OR` |
| An exact phrase, excluding files that contain “draft” | `"annual report" -draft` | Default |
| Excel workbooks with names starting with “budget” | `budget*.xlsx` | Names only |
| Two terms on the same line with up to three units between them, in either order | `temperature NEAR/3 electrolyte` | Default, uppercase `NEAR` |
| “electrolyte” even when you mistype it | `electrolite` | Fuzzy |
| “temperature” followed by “electrolyte” on the same line | `temperature.*electrolyte` | Regex |
| The same terms in order, allowing line breaks | `(?s)temperature.*electrolyte` | Regex |

With **Regex** on, RabSou treats the entire query as one regular expression and checks file names and contents separately. You can also select **Whole words** or **Match case**, filter by folder, extension, date modified, or size, and sort by relevance, size, date modified, or file type.

`NEAR` counts the units between the two terms. Each Chinese character counts as one unit, as does a run of letters or digits. Punctuation and whitespace are ignored. In `temperature of the test electrolyte`, the three intervening words are `of`, `the`, and `test`. If you omit `/3`, RabSou uses the distance set in **Settings → Search and Q&A**, initially 10.

## Results and keyboard navigation

For large searches, RabSou can show the top 500 files in their final order while it counts the remaining matches. You can browse, preview or open a file right away. Exports wait for the complete result set. Rarer terms carry more weight in multi-term searches, so the order may differ from v0.7.

Use F6 or Shift + F6 to switch regions. In the results, use Home, End, PageUp and PageDown to navigate and Shift + F10 or ⌘ + . for more actions. In the preview, hold Shift and use the arrow keys to select text. With no selection, adding evidence saves the paragraph containing the current match. On an evidence handle, use Alt + ↑ or ↓ to reorder items. Press ? outside a text field for all shortcuts.

## Refine and reuse results

- Click the empty search box or press ↓ to rerun a saved search or one of your last 10 searches.
- Click **Search within results** and enter another query. Each step has its own **Regex**, **Names only**, and filter settings.
- Open **Columns** to toggle **Breakdown** on the left and **Preview** on the right. Both are visible by default.
- Select **Hide duplicates** at the bottom of the breakdown to keep only the most recently modified file when matching passages are very similar.
- Enable **Fuzzy** to include English words with similar spellings and file names that match full pinyin or pinyin initials. These results follow exact matches. To use synonyms, edit, import, or export your list in **Settings → Search and Q&A**, then select **Synonyms** next to the search box. Regex mode disables both options.
- Click **Export** to save the results in their current order as CSV or XLSX.
- If a file is missing, open the diagnostic tool at the end of the list or on the empty results screen. Select or drop in the file to check exclusions, text extraction, filters, and matching step by step.

### Search a folder temporarily

Drag a folder into the main window or choose **Search a folder without indexing…** from the project menu. You can search file names right away. Matches in the contents appear as RabSou extracts text.

A temporary search keeps up to 20,000 of the most recently modified files and up to 1 GB of normalized text. It skips OCR for images and scanned pages. RabSou clears the cache when you exit the temporary search and keeps the queries out of your history. If you search the folder often, you can turn it into a project.

## Supported files

| File type | What you can search and preview |
| --- | --- |
| PDF | Existing text with lines rejoined where the layout wraps them. Switch between text and the original page to see highlights, turn pages, and zoom. |
| Word | Paragraphs and tables in DOCX, DOCM, DOTX, and DOTM files |
| Excel | Contents of XLSX, XLSM, XLTX, XLTM, and XLSB files, with sheet names and cell addresses |
| PowerPoint | Slide text and speaker notes in PPTX, PPTM, POTX, POTM, PPSX, and PPSM files |
| iWork | Body text in Pages, text cells in Numbers, and slide text in Keynote |
| OpenDocument | Paragraphs and headings in ODT and OTT, cells in ODS and OTS, and slides and notes in ODP and OTP |
| Notebooks and mind maps | Jupyter Notebook code, text, and plain-text output, up to 64 KiB per cell. Topics, notes, and labels in XMind 8 and newer XMind files. |
| E-books and help files | Uncompressed or PalmDOC-compressed text in MOBI, AZW, and AZW3 books, plus HTML pages in CHM files. Encrypted books are marked **Password required**. |
| Text, code, web pages, and email | TXT, Markdown, CSV, JSON, logs, common source code formats, HTML, RTF, EML, and EPUB |
| Images and scans | Text recognized in PNG, JPEG, TIFF, BMP, WebP, the primary image in HEIC, HEIF, and HIF files, and scanned PDFs. Check matches against the original image or page. |
| Legacy Office, WPS, and OFD | Best-effort text extraction from DOC, XLS, PPT, WPS, ET, DPS, WPT, ETT, DPT, and OFD files |

### File handling and local OCR

**Custom file types.** Open **Settings → Search and Q&A → Formats** to see unrecognized extensions in the current project, sorted by file count. For example, treat `.nfo` as text or ignore `.log`. Rules apply to all projects. Saving them triggers a rescan and leaves the original files intact.

**HEIC and HEIF** use the system decoder. If Windows reports a missing decoder, install **HEIF Image Extensions** and **HEVC Video Extensions** from the Microsoft Store, then retry the affected files.

**ZIP and 7z.** By default, RabSou searches only archive names. In **Manage projects**, open a folder and select **Search inside ZIP and 7z archives** to index the contents up to three levels deep.

**Images embedded in Office files.** This option is off by default. Document text becomes searchable first. Image recognition runs in the background and can be paused or resumed from the status bar. In **Manage projects**, open a folder and select **Search text in embedded images** to include text from images in Word, Excel, and PowerPoint files. If you turn the option off, the next index update removes the image text and keeps the document text.

**Local OCR** works with image files, scans, and embedded Office images. On first use, RabSou automatically downloads missing model files from GitHub. In **API settings → Images & PDFs**, local models appear first. Uninstalled models are disabled. If both image types use local OCR, they share one model. Once the model is ready, OCR works offline. Choose **Don’t ask again** to hide the initial OCR prompt for all projects on this device. You can still start OCR from **Not indexed** or **Partial** in the status bar.

For example, after OCR finishes, search for `"Sample ID"`, select the image of the handover form, and click **Image** to see the field on the original form.

![The sample ID search finds an image, a Word document, an Excel workbook, and a PDF. The preview outlines the matching field on the original form.](assets/screenshots/en/image-ocr.png)

### OCR API settings

In **Settings → Models and APIs → API settings → Images & PDFs**, choose an OCR service or model separately for **Image files** (such as PNG and JPEG) and **Office images**. Options include a local OCR model, **Baidu General OCR**, **Tencent General OCR**, **DeepSeek OCR**, **OCR.Space**, **Custom HTTP**, and **Vision model**.

- [Tencent General OCR](https://cloud.tencent.com/document/product/866/34937) uses the high-accuracy service. Enter your Tencent Cloud `SecretId` and `SecretKey`.
- [DeepSeek OCR](https://api-docs.deepseek.com/api/ocr/) requires an API key. You can save separate keys for image files, Office images, and entire PDFs. DeepSeek accepts [up to 100 MiB and 1,000 pages per PDF](https://api-docs.deepseek.com/guides/ocr/).
- [OCR.Space](https://ocr.space/ocrapi) uses an API key and Engine 2 for automatic language detection. Leave **PRO endpoint** blank for the free plan. RabSou automatically scales down images over 1 MB, preserving their aspect ratio. Entire PDFs are limited to 1 MB and 3 pages. If a PDF exceeds either limit, choose **Use image OCR for scanned pages**. PRO users can enter the HTTPS endpoint supplied by OCR.Space.

## Smart search and Ask AI

In **Settings → Models and APIs → API settings**, enter the endpoint URL and API key. Click **List models** or enter a model name manually, then click **Save and test**. Chat models can use Chat Completions or Responses. Embedding models use the Embeddings API. Your provider may charge for usage.

| Feature | How it works | What the selected service receives |
| --- | --- | --- |
| Smart search | Turn “presentations modified last month, excluding first drafts” into editable search criteria. You can undo the conversion. Searching for `battery` also finds its Chinese equivalent. RabSou can look up Chinese names by their pinyin initials and use matching passages to search for full names. | RabSou handles common Chinese–English equivalents locally. Depending on your sharing settings, it may send your question and the date. To check an abbreviation, it may send the abbreviation and up to 4 matching excerpts. |
| Ask AI | Summarize the files in your results. If there are no results, RabSou turns the question into a search and looks for evidence in the current project. Click a citation number to check the source. | Your question and the relevant passages you allow RabSou to send |
| Folder embeddings | Enable semantic search for individual folders to combine meaning and keyword matches. Pause or disable it at any time. | A local model embeds documents and queries on your device. An external embedding service receives searchable text from existing, new and updated files in batches, plus the query at search time. |
| Summarize this file | Right-click a search result or start from the preview. Select a range for files over 200,000 characters. | The chat service receives the full selected text in sections. For long files it also receives the key points and references to combine. |
| Compare files | Select two results to see common points, differences and details unique to either file. Click A and B citations to see the originals. | The chat service receives the selected text of both files in sections, then the two sets of key points. |

For example, enter “Find Word documents about high-temperature retests modified in November, excluding first drafts” and click **Smart search**. You can then edit the keywords, file types, and date range.

![Smart search converts the request to temperature retest -draft, filters for DOCX files modified in November, and previews the retest notes.](assets/screenshots/en/smart-search.png)

To compare two groups of samples, clear the filters, enter “How did the two groups compare after 200 cycles at 45 °C?” in the search box, and click **Ask AI**. Click a number in the answer to check the original passage in the report or retest notes.

<img src="assets/screenshots/en/answers.png" width="650" alt="Ask AI compares capacity retention across two sample groups and cites PDF pages and Word paragraphs.">

### Follow up, verify and save

- **Follow-up questions.** Each conversation supports up to 10 turns. After a summary or comparison, RabSou searches only the selected material. For each follow-up, it uses the last two exchanges, previously verified quotes, and passages retrieved for the current question.
- **Verify citations.** RabSou checks citation numbers, figures, and dates locally, sentence by sentence. **Verify citations after answering** is on by default. It sends the answer and cited passages to the chat service again, which may incur additional charges. Click a citation number to see the original text with verified quotes highlighted.
- **Copy answers.** Copy any answer as Markdown or plain text with its citations and verification labels.
- **Evidence.** Select text in the preview or add excerpts from citations or comparison results. Open **Evidence** in the status bar to view excerpts by file, reorder them, add notes, read the surrounding text, or delete entries.

## Let an agent search and cite your files

RabSou includes a read-only Model Context Protocol (MCP) server. It’s off by default. Move the app to its permanent location and create a project for the files you want to share.

1. In **Settings → Models and APIs → MCP settings**, select **Enable MCP**. Under **Projects clients can read**, select one or more projects.
2. Expand **Connect a client**. For [Codex CLI](https://learn.chatgpt.com/docs/extend/mcp?surface=cli), copy the **Codex command**. For other clients that support stdio, copy the **JSON configuration**.
3. Click **Save** in RabSou. Run the copied command in a terminal or merge the JSON into your client’s configuration. Reconnect the client to use the three tools below.

**Access scope.** Local clients can read all indexed text in the selected projects, including folders you add later. Switching projects in the main window keeps these permissions in place. Deselect a project and save to revoke access immediately, even for connected clients. Reconnect after granting access to another project or renaming a project. If a client uses a cloud model, it may send material from the conversation to the model provider. For writing tasks, consider creating a separate project with only the files you want the client to read.

**Pause access.** Clear **Enable MCP** and save to stop all clients from retrieving more material. Clients manage any content they’ve already retrieved. While MCP is enabled, clients can start the server on demand even after you quit RabSou. If a drive is offline, clients can still read the last indexed text.

Try asking your agent to do the following.

> Use RabSou to search for `temperature electrolyte -draft`. Compare two reports and write a paragraph summarizing the retest results. Check the samples, temperatures, and cycle counts. Cite the file name and page number for each figure. Flag anything that still needs verification.

| Tool | How to use it |
| --- | --- |
| `rabsou_search` | Pass `query` to search all authorized projects. Use `project` to specify one project by name and `exts` to filter by file type. A file in a shared folder appears once, with its authorized projects listed in `projects`. Results are ranked by relevance and include the relative path, folder ID, number of matches in the contents, `sourceId`, and an excerpt of up to 240 characters. The default is 5 files, with a maximum of 20. For the next page, pass the top-level `nextOffset` as `offset`. Use `modifiedFrom` and `modifiedTo` for inclusive local dates in `YYYY-MM-DD` format. Set `regex` to `true` to use a regular expression. |
| `rabsou_read` | Pass `sourceId` and optionally `find` to jump to a keyword in the file. Set `offset` to `passage.offset` to read from the start of the excerpt or to `passage.nextOffset` to continue reading. The default is 1,600 characters, with a maximum of 4,000. Each passage includes its `location` and original `text`. |
| `rabsou_page_image` | Pass a PDF’s `sourceId` and a one-based `page` to get the page as a PNG with its relative path and page count. The default `width` is 1,200 pixels and the maximum is 2,000. |

Cite the source using `projects`, `relative`, and `location`. Use `rootId` to distinguish files with the same name. If the file name matches and `count` is 0, the excerpt comes from the start of the file. If `partial` is true, the index covers only part of the content. When the indexed text changes, search again for a new `sourceId`.

### Local HTTP access

In **Settings → Models and APIs → MCP settings**, authorize the projects, select **Enable local HTTP access** and save. This read-only API is off by default and listens on the loopback interface only while RabSou is running. Copy the token and curl example from settings. Use `GET /v1/projects` to list projects and `POST /v1/search`, `POST /v1/read` or `POST /v1/page` to search, read or fetch a PDF page. Requests require a bearer token. Regenerating it immediately invalidates the previous one.

## Data and privacy

- **Data sharing** has three settings — **Off**, **Ask every time**, and **Send automatically**. RabSou applies the stricter of the global and folder rules.
- **External OCR** asks before sending by default. You can limit PDF OCR to scanned pages. Selecting DeepSeek OCR, OCR.Space, [MinerU](https://github.com/opendatalab/MinerU), or [UniParser](https://uniparser.dp.tech/) for PDF processing uploads the entire file, including pages that already have text.
- **Office images** are processed only in folders where embedded image search is on. With an external service, **Send automatically** sends images as needed. **Ask every time** shows the source document and waits for confirmation. **Off** logs the blocked request. RabSou reuses OCR results for the same image and engine.
- **Check for updates automatically** is on by default. You can turn it off in **Settings → Tools and about**. While running, RabSou checks GitHub for a stable release and compares versions locally. A dot on the Settings icon signals a new version. Open Settings and select the version notice to find the release link. Downloads and installation stay manual.
- **Use system proxy** is off by default. Once you enable it and save, API requests, uploads, result retrieval, model downloads, and update checks use the system proxy. Connections to the local machine are always direct.
- **Search history** is on by default and stores the last 100 searches locally. RabSou records a search if you stay on the results for 3 seconds after it completes, inspect a result, export, save the search, or search within the results. Turn off history in **Settings → Search and Q&A** or clear it in **Manage searches**. Saved searches are managed separately.
- **Local index.** The index contains extracted text. RabSou leaves it unencrypted and stores API keys in the system credential store.

## Upgrades and index health

**If index monitoring repeatedly stops after upgrading to v0.8 on Windows**, quit RabSou from the system tray, extract the entire ZIP for v0.9 or later into a new folder, and run `RabSou/rabsou.exe`. Keep your data directory intact. RabSou resumes the index upgrade and keeps your existing projects.

When upgrading from v0.7, RabSou backs up the user database and rebuilds the search index from stored text. The old index stays searchable. Allow about three times the index size in free space. Interrupted builds resume on restart.

Use **Settings → Tools and about → Index health** to check the databases, index and file changes. Review the estimated impact before selecting repairs. Rebuilding the source database requires a separate confirmation and rereads online files. For a local report, run `rabsou-cli check --report <file>`. Exit code 2 indicates findings.

## Everyday use

- **Appearance.** Choose System, Light, or Dark in **Settings**. The default theme color is Jade. You can also choose Rose, Apricot, Honey, Sprout, Lagoon, Sky, or Lilac.
- **Startup.** In **Settings**, turn on **Launch at login** and save to start RabSou automatically when you sign in. You can enable **Start silently** separately to keep the main window hidden at startup while indexing continues in the background.
- **Keep the index up to date.** RabSou updates the index as files change. Enable **Keep running when the window closes** to bring RabSou back with a custom global shortcut, from the menu bar, or from the system tray.
- **Search offline.** When an external or network drive disconnects, you can still search its last indexed text.
- **Troubleshoot missing files.** Click **Not indexed** in the status bar to see why files were skipped. Retry one file or click **Retry all** to retry every file that’s online. To rebuild the entire project index, choose **Clear cache and rebuild index** from the project menu.
- **Move to another computer.** In **Settings**, export a password-encrypted `.rabsou` backup. You can include API keys, project and folder paths, saved searches, and synonyms. Backups exclude search history, original files, indexes, and model files. Keep the password safe. It can’t be recovered.

## System requirements and runtimes

**Data compatibility.** The data format is frozen as of v1.0. Future database schema changes may only add to the existing schema.

| System | Version and processor | Runtimes |
| --- | --- | --- |
| macOS | macOS 15.0 Sequoia or later, Apple silicon (arm64) only | The interface uses the built-in WebKit framework. No additional runtime is required. |
| Windows | Windows 11, x64 (Intel or AMD) | The interface requires the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/#download-section), usually preinstalled on Windows 11. Local OCR and embeddings also require the [Microsoft Visual C++ v14 Redistributable (x64)](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist). |

## Open-source acknowledgments

Thank you to the authors, maintainers, and contributors of the projects below and to the communities that provide models, dictionaries, and public test data.

| Feature | Projects and contributions |
| --- | --- |
| Desktop interface | [Tauri](https://github.com/tauri-apps/tauri) connects Rust to the frontend. [Vue](https://github.com/vuejs/core) and [Pinia](https://github.com/vuejs/pinia) handle the interface and application state. [TanStack Virtual](https://github.com/TanStack/virtual) renders long lists on demand, and [global-hotkey](https://github.com/tauri-apps/global-hotkey) enables global shortcuts. |
| Full-text search | [Tantivy](https://github.com/quickwit-oss/tantivy) builds the full-text index. [regex and regex-syntax](https://github.com/rust-lang/regex) parse queries and check matches against the original text. [Rayon](https://github.com/rayon-rs/rayon) processes candidate files in parallel. |
| Chinese text and pinyin | The [Unicode Character Database](https://www.unicode.org/ucd/) and [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) support character normalization. [rust-pinyin](https://github.com/mozillazg/rust-pinyin) and [pinyin-data](https://github.com/mozillazg/pinyin-data) enable file name searches using full pinyin or initials. [tantivy-fst](https://docs.rs/tantivy-fst/latest/tantivy_fst/) helps Smart search narrow down documents by pinyin initials. |
| File scanning and updates | [glob](https://github.com/rust-lang/glob) matches exclusion patterns, [notify](https://github.com/notify-rs/notify) watches for file changes, and [BLAKE3](https://github.com/BLAKE3-team/BLAKE3) computes file hashes. |
| Local storage | [SQLite](https://sqlite.org/) and [rusqlite](https://github.com/rusqlite/rusqlite) store file metadata, text, and source locations. [Zstandard](https://github.com/meta/zstd) and [zstd-rs](https://github.com/gyscos/zstd-rs) compress the text and location data. |
| PDF extraction and preview | [PDFium](https://pdfium.googlesource.com/pdfium/) and [pdfium-render](https://github.com/ajrcarey/pdfium-render) read text coordinates and render pages. Thanks to [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) and [pypdfium2](https://github.com/pypdfium2-team/pypdfium2) for prebuilt libraries and testing tools. |
| Documents and email | [office_oxide](https://github.com/yfedoseev/office_oxide) parses Office documents. [zip](https://github.com/zip-rs/zip2) and [quick-xml](https://github.com/tafia/quick-xml) read EPUB and OFD files. [html5ever](https://github.com/servo/html5ever) processes web pages, [mail-parser](https://github.com/stalwartlabs/mail-parser) parses email, and [encoding_rs](https://github.com/hsivonen/encoding_rs) handles character encodings. |
| E-books and help files | [mobi](https://github.com/vv9k/mobi-rs) reads e-book records and encodings. [lzxd](https://github.com/Lonami/lzxd) decompresses CHM data blocks. |
| iWork | [snap](https://github.com/BurntSushi/rust-snappy) decompresses IWA components. |
| Archives | [zip](https://github.com/zip-rs/zip2) reads ZIP files. [sevenz-rust2](https://github.com/hasenbanck/sevenz-rust2) reads 7z archives in block order. |
| Images and local OCR | [image](https://github.com/image-rs/image) and [image-webp](https://github.com/image-rs/image-webp) process images. RabSou uses [oar-ocr](https://github.com/GreatV/oar-ocr), [ort](https://github.com/pykeio/ort), and [ONNX Runtime](https://github.com/microsoft/onnxruntime) to run PP-OCRv6 models from [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) locally. The ONNX models and dictionaries come from the [oar-ocr release assets](https://github.com/GreatV/oar-ocr/releases/tag/v0.7.0). RabSou verifies file hashes with [sha2](https://github.com/RustCrypto/hashes/tree/master/sha2). |
| Excel export | [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter) writes search results and search criteria to separate sheets in one workbook. |
| Interprocess communication and MCP | [Serde](https://github.com/serde-rs/serde) and [rmp-serde](https://github.com/3Hren/msgpack-rust) encode and decode MessagePack messages between processes. [serde_json](https://github.com/serde-rs/json) reads and writes MCP requests and responses. |
| External APIs and update checks | [reqwest](https://github.com/seanmonstar/reqwest) handles API requests, model downloads, and update checks. [semver](https://github.com/dtolnay/semver) compares version numbers locally. |
| Credentials and backups | RabSou uses [security-framework](https://github.com/kornelski/rust-security-framework) to access macOS Keychain and [keyring](https://github.com/open-source-cooperative/keyring-rs) to access Windows Credential Manager. [ring](https://github.com/briansmith/ring) encrypts and decrypts settings backups. [zeroize](https://github.com/RustCrypto/utils/tree/master/zeroize) clears temporary keys after use. |

RabSou is licensed under [AGPL-3.0-only](LICENSE). The source code and release packages include the [Unicode data license](crates/text/UNICODE-LICENSE.txt) and the [pinyin data license](crates/index/PINYIN-LICENSE.txt).

Release packages also include the [PDFium licenses](https://github.com/pypdfium2-team/pypdfium2/tree/main/LICENSES), the [ONNX Runtime license](https://github.com/microsoft/onnxruntime/blob/main/LICENSE), and its [third-party notices](https://github.com/microsoft/onnxruntime/blob/main/ThirdPartyNotices.txt). The Windows build statically links [LLVM’s libunwind](https://github.com/llvm/llvm-project/tree/main/libunwind) and includes `LLVM-LICENSE.txt`.
