// SPDX-License-Identifier: AGPL-3.0-only
//! 只对合成压缩包的临时副本做检索、预览和打开验证，不调用桌面默认应用。
use rabsou::{SearchRequest, SearchSpec, Session};
use std::{fs, path::PathBuf, process::ExitCode, sync::Arc};

fn verify() -> Result<(), &'static str> {
    let source = PathBuf::from(std::env::args_os().nth(1).ok_or("缺少样本目录")?);
    for ext in ["zip", "7z"] {
        let root = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let name = format!("合同.{ext}");
        let path = root.path().canonicalize().unwrap().join(&name);
        fs::copy(source.join(&name), &path).unwrap();
        let db = data.path();
        let id = indexer::add_root(db, root.path()).unwrap();
        indexer::index(db).unwrap();
        assert!(!Session::open(db, 1, 0)?.status.roots[0].archives);
        indexer::update_root(db, id, &[], Some(true), None).unwrap();
        indexer::index(db).unwrap();
        let session = Arc::new(Session::open(db, 2, 0)?);
        assert!(session.status.roots[0].archives);
        let query = |id, term: &str| {
            session.search(&SearchRequest {
                query_id: id,
                spec: SearchSpec {
                    text: term.into(),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let hits = query(1, "归档资料")?;
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert!(!hit.offline);
        assert_eq!(hit.container.as_ref().unwrap().name, name);
        assert_eq!(hit.member_dir, "附件");
        let file = hit.file_id;
        assert!(
            session
                .preview(1, file, Default::default())?
                .unwrap()
                .text
                .contains("归档资料")
        );
        assert_eq!(session.file(file).unwrap(), path);
        let (copy, temporary) = session.open_path(file, temp.path())?;
        assert!(temporary && copy.metadata().unwrap().permissions().readonly());
        assert_eq!(fs::read_to_string(&copy).unwrap(), "归档资料正文");
        assert!(copy.starts_with(temp.path().join("rabsou-open")));
        rabsou::cleanup_copies(temp.path());
        assert!(!copy.exists());
        let hits = query(2, "图样")?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].member_dir, "内层.zip/图集");
        let img = hits[0].file_id;
        let page = session.page_image(Some(2), img, 0, 1.)?;
        assert_eq!(&page.webp[8..12], b"WEBP");
        assert!(session.page_marks(2, img, 0, 1.)?.is_empty());
        let hits = query(3, "ArchivePreview")?;
        assert_eq!(hits.len(), 1);
        let pdf = hits[0].file_id;
        assert_eq!(session.page_image(Some(3), pdf, 0, 1.)?.count, 1);
        assert!(!session.page_marks(3, pdf, 0, 1.)?.is_empty());
        fs::copy(source.join(format!("改写.{ext}")), &path).unwrap();
        assert!(session.open_path(file, temp.path()).is_err());
        indexer::update_root(db, id, &[], Some(false), None).unwrap();
        assert_eq!(
            indexer::files(&store::Reader::open(db).unwrap())
                .unwrap()
                .len(),
            1
        );
        println!(
            "{ext} 位置与定位=正确 文本预览=通过 嵌套图片=通过 PDF高亮=通过 只读与清理=通过 改写拦截=通过 关闭后成员=0"
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Some(code) = indexer::run_child() {
        return code;
    }
    match verify() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
