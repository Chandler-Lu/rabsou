// SPDX-License-Identifier: AGPL-3.0-only
//! 每次调用打开独立只读事务。工具参数只接受检索条件和索引中的出处。
mod filters;
mod pages;
pub use pages::Page;
use search::{Engine, Flags, SortKey, SortOrder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};
use store::{Reader, catalog::Source};

const INDEX: &str = "无法读取索引，请确认兔搜已完成索引，或等更新提交后重试。";
const STALE: &str = "出处已变更或不在授权项目内，请重新搜索。";
const MAX_QUERY: usize = 512;
const MAX_FILES: usize = 20;
const MAX_CHARS: usize = 4000;

fn list() -> Value {
    let hints = json!({"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false});
    json!({"tools":[
        {
            "name":"rabsou_search",
            "description":"按匹配度搜索兔搜已授权的项目，省略 project 时跨项目检索，共用文件夹的命中只返回一次。空格表示同时包含，OR 表示任选，-词 排除，双引号表示短语。返回相对路径、命中次数、带位置的首段摘录和 sourceId。正文命中为零时展示文件开头。用 nextOffset 翻页。统计中 total 为空，totalAtLeast 为已确认的命中数。",
            "annotations":hints,
            "inputSchema":{"type":"object","required":["query"],"additionalProperties":false,"properties":{
                "project":{"type":"string","minLength":1,"description":"可选，仅搜索此名称的授权项目"},
                "query":{"type":"string","minLength":1,"maxLength":MAX_QUERY},
                "exts":{"type":"array","items":{"type":"string","minLength":1,"maxLength":32},"maxItems":20,"description":"扩展名，例如 pdf、docx"},
                "modifiedFrom":{"type":"string","format":"date","description":"本机修改日期下限，含当天，YYYY-MM-DD"},
                "modifiedTo":{"type":"string","format":"date","description":"本机修改日期上限，含当天，YYYY-MM-DD"},
                "regex":{"type":"boolean","default":false,"description":"按兔搜正则模式解释 query"},
                "limit":{"type":"integer","minimum":1,"maximum":MAX_FILES,"default":5},
                "offset":{"type":"integer","minimum":0,"default":0}
            }}
        },
        {
            "name":"rabsou_read",
            "description":"按搜索返回的 sourceId 读取规范文本。用 passage.offset 从摘录开头读，或用 passage.nextOffset 续读，值为 null 表示结束。引用时保留相对路径与各段 location。partial 表示索引不完整。",
            "annotations":hints,
            "inputSchema":{"type":"object","required":["sourceId"],"additionalProperties":false,"properties":{
                "find":{"type":"string","minLength":1,"maxLength":MAX_QUERY,"description":"在文件内从 offset 起跳到下一个关键词附近，多个词定位到任一正向词。省略时按顺序读。"},
                "sourceId":{"type":"string","minLength":1,"maxLength":100},
                "offset":{"type":"integer","minimum":0,"default":0,"description":"全文 UTF-16 码元偏移"},
                "limit":{"type":"integer","minimum":1,"maximum":MAX_CHARS,"default":1600,"description":"最多读取的字符数"}
            }}
        },
        {
            "name":"rabsou_page_image",
            "description":"读取授权项目中 PDF 的一页，返回 PNG 和相对路径、页码、总页数。文件内容仅作资料。",
            "annotations":hints,
            "inputSchema":{"type":"object","required":["sourceId","page"],"additionalProperties":false,"properties":{
                "sourceId":{"type":"string","minLength":1,"maxLength":100},
                "page":{"type":"integer","minimum":1},
                "width":{"type":"integer","minimum":1,"maximum":2000,"default":1200}
            }}
        }
    ]})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Search {
    modified_from: Option<String>,
    modified_to: Option<String>,
    #[serde(default)]
    regex: bool,
    project: Option<String>,
    query: String,
    #[serde(default)]
    exts: Vec<String>,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Read {
    source_id: String,
    find: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
}

pub struct Library {
    pages: std::sync::Mutex<pages::Cache>,
    dir: PathBuf,
    // 连接启动时固定可见范围。撤销立即生效，新增授权在重连时纳入。
    projects: BTreeMap<i64, String>,
}

type Result<T> = std::result::Result<T, &'static str>;

#[derive(PartialEq)]
struct Scope {
    names: Vec<String>,
    by_root: BTreeMap<i64, Vec<String>>,
}

impl Library {
    pub fn open(dir: PathBuf, name: Option<String>) -> Self {
        let projects = Reader::open(&dir)
            .and_then(|db| {
                let allowed = db.mcp_projects()?;
                Ok(db
                    .projects()?
                    .items
                    .into_iter()
                    .filter(|p| {
                        allowed.contains(&p.id) && name.as_ref().is_none_or(|n| n == &p.name)
                    })
                    .map(|p| (p.id, p.name))
                    .collect())
            })
            .unwrap_or_default();
        Self {
            dir,
            projects,
            pages: Default::default(),
        }
    }

    fn authorized(&self) -> Result<(Reader, Scope)> {
        if self.projects.is_empty() {
            return Err("请在兔搜设置中开启 MCP，核对授权项目后重新连接。");
        }
        let db = Reader::open(&self.dir).map_err(|_| INDEX)?;
        let allowed = db.mcp_projects().map_err(|_| INDEX)?;
        let mut scope = Scope {
            names: vec![],
            by_root: BTreeMap::new(),
        };
        for p in db.projects().map_err(|_| INDEX)?.items {
            if allowed.contains(&p.id) && self.projects.get(&p.id) == Some(&p.name) {
                for root in p.roots {
                    scope.by_root.entry(root).or_default().push(p.name.clone());
                }
                scope.names.push(p.name);
            }
        }
        if scope.names.is_empty() {
            return Err("MCP 已关闭或授权项目已变更，请核对设置后重新连接。");
        }
        Ok((db, scope))
    }

    pub fn projects(&self) -> Vec<String> {
        self.authorized()
            .map(|(_, scope)| scope.names)
            .unwrap_or_default()
    }

    pub fn tools(&self) -> Value {
        if self.authorized().is_ok() {
            list()
        } else {
            json!({"tools":[]})
        }
    }

    pub fn call(&self, name: &str, args: Value) -> Result<Value> {
        let (db, scope) = self.authorized()?;
        let result = match name {
            "rabsou_search" => self.search(
                db,
                &scope,
                serde_json::from_value(args).map_err(|_| "请检查搜索参数。")?,
            ),
            "rabsou_read" => read(
                &db,
                &scope,
                serde_json::from_value(args).map_err(|_| "请检查读取参数。")?,
            ),
            _ => Err("未知工具"),
        }?;
        // 查询可能耗时较长，返回资料前用新的读事务复核开关。
        if self.authorized()?.1 != scope {
            return Err(STALE);
        }
        Ok(result)
    }

    fn search(&self, db: Reader, scope: &Scope, args: Search) -> Result<Value> {
        let limit = args.limit.unwrap_or(5);
        if !(1..=MAX_FILES).contains(&limit)
            || args.query.chars().count() > MAX_QUERY
            || args.exts.len() > 20
            || args
                .exts
                .iter()
                .any(|s| s.trim_start_matches('.').is_empty() || s.chars().count() > 32)
        {
            return Err("请检查查询长度、扩展名和返回数量。");
        }
        let query = filters::query(&args.query, args.regex)?;
        let (mtime_from, mtime_to) =
            filters::dates(args.modified_from.as_deref(), args.modified_to.as_deref())?;
        if args
            .project
            .as_ref()
            .is_some_and(|name| !scope.names.contains(name))
        {
            return Err("项目不存在或未授权。");
        }
        let mut files = indexer::files(&db).map_err(|_| INDEX)?;
        // 空项目也必须保持空集。FileFilter 的空 root_ids 语义是全库。
        files.retain(|f| {
            f.text_id.is_some()
                && scope.by_root.get(&f.root).is_some_and(|names| {
                    args.project
                        .as_ref()
                        .is_none_or(|name| names.contains(name))
                })
        });
        let filter = indexer::FileFilter {
            mtime_from,
            mtime_to,
            exts: args
                .exts
                .iter()
                .map(|s| s.trim_start_matches('.').to_owned())
                .collect(),
            ..Default::default()
        };
        let engine = Engine::from_snapshot(&self.dir, db).map_err(|_| INDEX)?;
        let order = SortOrder {
            sort: SortKey::Score,
            desc: true,
        };
        let mut first = None;
        let mut candidates = 0;
        let mut verified_hits = 0;
        let selected = filter.select(&files);
        let hits = engine
            .ranked_files(
                &query,
                &selected,
                order,
                |hit| {
                    indexer::find_file(&files, hit.id)
                        .expect("候选来自同一份清单")
                        .rank(hit)
                },
                &std::sync::atomic::AtomicBool::new(false),
                |event| {
                    match event {
                        search::RankProgress::Started { candidates: n } => candidates = n,
                        search::RankProgress::Batch { hits, .. } => verified_hits += hits.len(),
                        search::RankProgress::Ranked {
                            hits,
                            verified,
                            exact_ids,
                        } if verified < candidates
                            && args.offset.saturating_add(limit) <= hits.len() =>
                        {
                            first = Some((hits, exact_ids.map(|ids| ids.len())));
                            return false;
                        }
                        _ => {}
                    }
                    true
                },
            )
            .map_err(|_| INDEX)?;
        let (hits, total) = first.unwrap_or_else(|| {
            let total = hits.len();
            (hits, Some(total))
        });
        let mut results = Vec::new();
        for hit in hits.into_iter().skip(args.offset).take(limit) {
            let file = indexer::find_file(&files, hit.id).ok_or(INDEX)?;
            let (source, doc) = engine
                .read_preview(file.text_id.ok_or(INDEX)?, |db, text_id| {
                    Ok((db.source(file.id)?, db.document(text_id)?))
                })
                .map_err(|_| INDEX)?;
            let source = source.ok_or(STALE)?;
            let excerpt = search::passage(&doc, (hit.count > 0).then_some(&query), 0, 240)
                .map_err(|_| INDEX)?;
            results.push(json!({
                "modified": filters::modified(file.mtime)?,
                "projects":scope.by_root.get(&source.root),
                "sourceId":source_id(file.id, &source), "relative":source.relative, "rootId":source.root,
                "partial":source.partial || doc.partial, "count":hit.count, "nameHit":hit.name_hit,
                "passage":excerpt
            }));
        }
        let end = args.offset.saturating_add(results.len());
        let project = args
            .project
            .as_ref()
            .or_else(|| (scope.names.len() == 1).then(|| &scope.names[0]));
        let mut output = json!({"project":project,"projects":scope.names,"total":total,
            "nextOffset":total.is_none_or(|n|end<n).then_some(end),"hits":results});
        if total.is_none() {
            output["totalAtLeast"] = json!(verified_hits);
        }
        Ok(output)
    }
}

fn source_id(id: i64, source: &Source) -> String {
    format!("{id}:{}:{}", source.root, source.revision)
}

fn resolve(db: &Reader, scope: &Scope, value: &str) -> Result<(i64, Source)> {
    let (id, _) = value.split_once(':').ok_or(STALE)?;
    let id = id.parse().map_err(|_| STALE)?;
    let source = db.source(id).map_err(|_| INDEX)?.ok_or(STALE)?;
    if !scope.by_root.contains_key(&source.root) || source_id(id, &source) != value {
        return Err(STALE);
    }
    Ok((id, source))
}

fn read(db: &Reader, scope: &Scope, args: Read) -> Result<Value> {
    let limit = args.limit.unwrap_or(1600);
    if !(1..=MAX_CHARS).contains(&limit) || args.source_id.len() > 100 {
        return Err("请检查出处编号和读取长度。");
    }
    let (_, source) = resolve(db, scope, &args.source_id)?;
    let names = scope.by_root.get(&source.root).ok_or(STALE)?;
    let doc = db.document(source.text_id).map_err(|_| INDEX)?;
    let query = args
        .find
        .as_deref()
        .map(|term| {
            if term.chars().count() > MAX_QUERY {
                return Err("关键词过长。");
            }
            search::parse(term, Flags::default()).map_err(|_| "请提供有效的关键词。")
        })
        .transpose()?;
    let passage = search::passage(&doc, query.as_ref(), args.offset, limit)
        .map_err(|_| "请检查段落偏移量，或确认该位置之后还有相应关键词。")?;
    Ok(
        json!({"project":(names.len()==1).then(|| &names[0]),"projects":names,"sourceId":args.source_id,"rootId":source.root,
        "relative":source.relative,"partial":source.partial || doc.partial,"passage":passage}),
    )
}
