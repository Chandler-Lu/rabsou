// SPDX-License-Identifier: AGPL-3.0-only
//! 每次调用打开独立只读事务。工具参数只接受检索条件和索引中的出处。
use search::{Engine, Flags, SortKey, SortOrder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use store::{Reader, catalog::Source, projects::Project};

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
            "description":"在兔搜已索引的单个项目中按匹配度搜索。空格表示同时包含，OR 表示任选，-词 排除，双引号表示短语。返回相对路径、命中次数、带位置的首段摘录和 sourceId。正文命中为零时展示文件开头。用 nextOffset 翻页。",
            "annotations":hints,
            "inputSchema":{"type":"object","required":["query"],"additionalProperties":false,"properties":{
                "query":{"type":"string","minLength":1,"maxLength":MAX_QUERY},
                "exts":{"type":"array","items":{"type":"string","minLength":1,"maxLength":32},"maxItems":20,"description":"扩展名，例如 pdf、docx"},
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
        }
    ]})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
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
    dir: PathBuf,
    project: Option<(i64, String)>,
}

type Result<T> = std::result::Result<T, &'static str>;

impl Library {
    pub fn open(dir: PathBuf, name: Option<String>) -> Self {
        let project = Reader::open(&dir).ok().and_then(|db| {
            let id = db.mcp_project().ok()??;
            let selected = db.projects().ok()?.items.into_iter().find(|p| p.id == id)?;
            if name.is_some_and(|value| value != selected.name) {
                return None;
            }
            Some((id, selected.name))
        });
        Self { dir, project }
    }

    fn authorized(&self) -> Result<Reader> {
        let Some((id, _)) = &self.project else {
            return Err("请在兔搜设置中开启 MCP，核对授权项目后重新连接。");
        };
        let db = Reader::open(&self.dir).map_err(|_| INDEX)?;
        if db.mcp_project().map_err(|_| INDEX)? != Some(*id) {
            return Err("MCP 已关闭或授权项目已变更，请核对设置后重新连接。");
        }
        Ok(db)
    }

    pub fn tools(&self) -> Value {
        if self.authorized().is_ok() {
            list()
        } else {
            json!({"tools":[]})
        }
    }

    pub fn call(&self, name: &str, args: Value) -> Result<Value> {
        let db = self.authorized()?;
        let (id, name_at_start) = self.project.as_ref().ok_or(STALE)?;
        let projects = db.projects().map_err(|_| INDEX)?;
        let project = projects
            .items
            .iter()
            .find(|p| p.id == *id && p.name == *name_at_start)
            .ok_or("项目已删除或更名，请核对项目并重启 MCP。")?;
        let result = match name {
            "rabsou_search" => self.search(
                db,
                project,
                serde_json::from_value(args).map_err(|_| "请检查搜索参数。")?,
            ),
            "rabsou_read" => read(
                &db,
                project,
                serde_json::from_value(args).map_err(|_| "请检查读取参数。")?,
            ),
            _ => Err("未知工具"),
        }?;
        // 查询可能耗时较长，返回资料前用新的读事务复核开关。
        self.authorized()?;
        Ok(result)
    }

    fn search(&self, db: Reader, project: &Project, args: Search) -> Result<Value> {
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
        let query = search::parse(&args.query, Flags::default())
            .map_err(|_| "请至少提供一个有效的非排除词。")?;
        let mut files = indexer::files(&db).map_err(|_| INDEX)?;
        // 空项目也必须保持空集。FileFilter 的空 root_ids 语义是全库。
        files.retain(|f| f.text_id.is_some() && project.roots.contains(&f.root));
        let filter = indexer::FileFilter {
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
        let hits =
            indexer::search_files(&engine, &query, &files, &filter, order).map_err(|_| INDEX)?;
        let total = hits.len();
        let mut results = Vec::new();
        for (file, hit) in hits.into_iter().skip(args.offset).take(limit) {
            let (source, doc) = engine
                .read_preview(file.text_id.ok_or(INDEX)?, |db, text_id| {
                    Ok((db.source(file.id)?, db.document(text_id)?))
                })
                .map_err(|_| INDEX)?;
            let source = source.ok_or(STALE)?;
            let excerpt = search::passage(&doc, (hit.count > 0).then_some(&query), 0, 240)
                .map_err(|_| INDEX)?;
            results.push(json!({
                "sourceId":source_id(file.id, &source), "relative":source.relative, "rootId":source.root,
                "partial":source.partial || doc.partial, "count":hit.count, "nameHit":hit.name_hit,
                "passage":excerpt
            }));
        }
        let end = args.offset.saturating_add(results.len());
        Ok(
            json!({"project":project.name,"total":total,"nextOffset":(end<total).then_some(end),"hits":results}),
        )
    }
}

fn source_id(id: i64, source: &Source) -> String {
    format!("{id}:{}:{}", source.root, source.revision)
}

fn read(db: &Reader, project: &Project, args: Read) -> Result<Value> {
    let limit = args.limit.unwrap_or(1600);
    if !(1..=MAX_CHARS).contains(&limit) || args.source_id.len() > 100 {
        return Err("请检查出处编号和读取长度。");
    }
    let (id, _) = args.source_id.split_once(':').ok_or(STALE)?;
    let id = id.parse().map_err(|_| STALE)?;
    let source = db.source(id).map_err(|_| INDEX)?.ok_or(STALE)?;
    if !project.roots.contains(&source.root) || source_id(id, &source) != args.source_id {
        return Err(STALE);
    }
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
        json!({"project":project.name,"sourceId":args.source_id,"rootId":source.root,
        "relative":source.relative,"partial":source.partial || doc.partial,"passage":passage}),
    )
}
