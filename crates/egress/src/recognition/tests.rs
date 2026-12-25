// SPDX-License-Identifier: AGPL-3.0-only
//! 假服务接收已编码的真实 HTTP 请求，不读取系统钥匙串，不建立连接。
mod providers;
mod space;
use super::*;
use crate::{Image, Mode, Pdf, Policy, load, save};
use reqwest::blocking::Request;
use serde_json::json;
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{Cursor, Write},
    path::PathBuf,
    sync::Arc,
};

#[derive(Default)]
struct Fake {
    accounts: RefCell<Vec<String>>,
    sent: Vec<Request>,
    replies: VecDeque<Result<Response>>,
    pending: RefCell<Option<String>>,
}

impl Fake {
    fn reply(&mut self, value: Value) {
        self.response(200, value.to_string().into_bytes())
    }
    fn response(&mut self, status: u16, bytes: Vec<u8>) {
        self.replies.push_back(Ok(Response { status, bytes }))
    }
    fn body(&mut self, index: usize) -> String {
        String::from_utf8_lossy(
            self.sent[index]
                .body_mut()
                .as_mut()
                .unwrap()
                .buffer()
                .unwrap(),
        )
        .to_string()
    }
}
impl Transport for Fake {
    fn credentials(&self, service: service::Service<'_>) -> Result<Credential> {
        self.accounts.borrow_mut().push(service.account()?);
        Ok(Credential {
            key: uuid::Uuid::new_v4().to_string(),
            secret: uuid::Uuid::new_v4().to_string(),
        })
    }
    fn execute(&mut self, _: Client, request: Request, _: u64) -> Result<Response> {
        self.sent.push(request);
        self.replies.pop_front().expect("不应重复请求")
    }
    fn wait(&self) {}
    fn pending(&self, _: &str, value: Option<&str>) -> Result<Option<String>> {
        if let Some(id) = value {
            *self.pending.borrow_mut() = (!id.is_empty()).then(|| id.to_string())
        }
        Ok(self.pending.borrow().clone())
    }
}

struct Sample {
    dir: tempfile::TempDir,
    path: PathBuf,
    job: Document,
    consent: Arc<Confirmations>,
}

impl Sample {
    fn new(image: Image, pdf: Pdf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        store::create(root, []).unwrap();
        store::catalog::register(root, "volume", "/", "alpha", 1).unwrap();
        let mut cfg = load(root).unwrap();
        cfg.policy = Policy {
            image,
            pdf,
            global: Mode::Auto,
            model: "vision".into(),
            endpoint: if image == Image::OcrSpace {
                String::new()
            } else {
                "https://mock.external.test/recognize".into()
            },
            ..Default::default()
        };
        let cfg = save(root, cfg).unwrap();
        let plan = cfg.policy.plan();
        let name = if plan.whole {
            "合成.pdf"
        } else {
            "合成.png"
        };
        let path = root.join(name);
        let bytes = b"%PDF-1.7\nsample";
        std::fs::write(&path, bytes).unwrap();
        let job = Document {
            embedded: false,
            root: cfg.roots[0].id,
            identity: cfg.roots[0].identity.clone(),
            engine: plan.pdf.or(plan.image).unwrap(),
            hash: blake3::hash(bytes).into(),
            relative: name.into(),
            pages: 2,
            page: (!plan.whole).then_some(0),
        };
        Self {
            dir,
            path,
            job,
            consent: Default::default(),
        }
    }
    fn run(&self, api: &mut Fake) -> Result<Pages> {
        run(
            self.dir.path(),
            &self.consent,
            &self.job,
            &self.path,
            |_| {
                Ok(Picture {
                    png: b"png".to_vec(),
                    width: 100,
                    height: 200,
                })
            },
            api,
        )
    }
}

#[test]
fn raw_png_pixels_and_streamed_vision() {
    let mut api = Fake::default();
    let http = Sample::new(Image::Http, Pdf::Local);
    api.reply(json!({"lines":[{"text":"合成","box":[5,10,100,100],"conf":0.73}]}));
    assert_eq!(
        http.run(&mut api).unwrap()[0][0].rect,
        [0.05, 0.05, 1., 0.5]
    );
    assert_eq!(api.sent[0].headers()["Content-Type"], "image/png");
    assert_eq!(api.body(0), "png");
    let vision = Sample::new(Image::Vision, Pdf::Local);
    let frame = json!({"choices":[{"delta":{"content":"第一行\n第二行"}}]});
    api.response(200, format!("data: {frame}\n\ndata: [DONE]\n").into_bytes());
    let rows = vision.run(&mut api).unwrap();
    assert_eq!(rows[0][1].text, "第二行");
    assert_eq!(rows[0][0].rect, FULL);
    assert!(api.body(1).contains("data:image/png;base64,"));
}

#[test]
fn failed_requests_are_bounded_and_sanitized() {
    for image in [
        Image::Http,
        Image::Vision,
        Image::Tencent,
        Image::Deepseek,
        Image::OcrSpace,
    ] {
        let sample = Sample::new(image, Pdf::Local);
        for (status, reason) in [
            (0, TIMEOUT),
            (402, LIMIT),
            (413, TOO_BIG),
            (429, LIMIT),
            (503, FAILED),
            (403, AUTH),
            (302, FAILED),
            (200, BAD),
        ] {
            let mut api = Fake::default();
            if status == 0 {
                api.replies.push_back(Err(TIMEOUT));
            } else {
                api.response(status, b"private details".to_vec())
            }
            assert_eq!(sample.run(&mut api).unwrap_err(), reason);
            assert_eq!(api.sent.len(), 1);
        }
    }
}

#[test]
fn baidu_uses_form_and_never_logs_access_token() {
    let sample = Sample::new(Image::Baidu, Pdf::Local);
    let mut api = Fake::default();
    let id = uuid::Uuid::new_v4().to_string();
    api.reply(json!({"access_token":id}));
    api.reply(json!({"words_result":[{"words":"百度","probability":{"average":0.64}}]}));
    let line = &sample.run(&mut api).unwrap()[0][0];
    assert_eq!((line.conf, line.rect), (0.64, FULL));
    assert_eq!(api.sent[0].url().path(), "/oauth/2.0/token");
    assert!(api.body(0).contains("client_credentials"));
    assert_eq!(api.sent[1].url().path(), "/rest/2.0/ocr/v1/general_basic");
    assert!(api.body(1).contains("image=cG5n"));
    let records = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(records.len(), 1);
    let data = serde_json::to_string(&records).unwrap();
    assert!(!data.contains(&id) && !data.contains("合成"));
    api.reply(json!({"access_token":id}));
    api.reply(json!({"error_code":18}));
    assert_eq!(sample.run(&mut api).unwrap_err(), LIMIT);
}

#[test]
fn decline_or_disable_blocks_even_preflight_and_stale_engines() {
    for (image, pdf) in [
        (Image::Baidu, Pdf::Local),
        (Image::Tencent, Pdf::Local),
        (Image::Deepseek, Pdf::Local),
        (Image::Local, Pdf::Deepseek),
        (Image::OcrSpace, Pdf::Local),
        (Image::Local, Pdf::OcrSpace),
        (Image::Local, Pdf::Mineru),
        (Image::Local, Pdf::Uniparser),
    ] {
        let sample = Sample::new(image, pdf);
        let mut api = Fake::default();
        for mode in [Mode::Manual, Mode::Off] {
            let mut cfg = load(sample.dir.path()).unwrap();
            cfg.roots[0].mode = Some(mode);
            save(sample.dir.path(), cfg).unwrap();
            let weak = Arc::downgrade(&sample.consent);
            sample.consent.subscribe(move |n| {
                if n.closed {
                    return true;
                }
                assert_eq!(
                    n.files[0].name,
                    if pdf == Pdf::Local {
                        "合成.png"
                    } else {
                        "合成.pdf"
                    }
                );
                weak.upgrade().unwrap().answer(n.request_id, false)
            });
            assert!(sample.run(&mut api).is_err());
        }
        let mut cfg = load(sample.dir.path()).unwrap();
        cfg.roots[0].mode = None;
        cfg.policy.pdf = Pdf::Local;
        cfg.policy.image = Image::Local;
        save(sample.dir.path(), cfg).unwrap();
        assert_eq!(sample.run(&mut api).unwrap_err(), CHANGED);
        assert!(api.sent.is_empty());
        assert!(api.accounts.borrow().is_empty());
    }
}

fn mineru(url: &str) -> Value {
    json!({"code":0,"data":{"batch_id":"abc-1","file_urls":[url]}})
}

#[test]
fn mineru_signed_requests_have_no_auth_and_only_content_is_read() {
    let sample = Sample::new(Image::Local, Pdf::Mineru);
    let mut api = Fake::default();
    api.reply(mineru(
        "https://mineru.oss-cn-shanghai.aliyuncs.com/api-upload/1",
    ));
    api.response(200, vec![]);
    api.reply(json!({"code":0,"data":{"extract_result":[{"state":"pending"}]}}));
    api.reply(json!({"code":0,"data":{"extract_result":[{"state":"done","full_zip_url":"https://cdn-mineru.openxlab.org.cn/pdf/a.zip"}]}}));
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "a/content_list.json",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(
        json!([{"page_idx":1,"text":"合成","bbox":[100,200,600,700]}])
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    api.response(200, zip.finish().unwrap().into_inner());
    let pages = sample.run(&mut api).unwrap();
    assert_eq!(pages[1][0].rect, [0.1, 0.2, 0.6, 0.7]);
    assert!(api.body(0).contains("document.pdf") && !api.body(0).contains("合成"));
    assert_eq!(api.sent[1].method(), "PUT");
    assert!(!api.sent[1].headers().contains_key("Content-Type"));
    for i in [1, 4] {
        assert!(!api.sent[i].headers().contains_key("Authorization"))
    }
    let logs = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs[0].endpoint,
        "https://mineru.oss-cn-shanghai.aliyuncs.com"
    );
    assert_eq!(logs[0].files[0].pages, 2);
}

#[test]
fn mineru_cannot_redirect_a_document_to_another_host() {
    let sample = Sample::new(Image::Local, Pdf::Mineru);
    for url in [
        "http://mineru.oss-cn-shanghai.aliyuncs.com/",
        "https://mineru.oss-cn-shanghai.aliyuncs.com.invalid/",
        "https://127.0.0.1/",
    ] {
        let mut api = Fake::default();
        api.reply(mineru(url));
        assert!(sample.run(&mut api).is_err());
        assert_eq!(api.sent.len(), 1);
    }
}

#[test]
fn uni_reuses_task_after_timeout_and_waits_for_payment() {
    let sample = Sample::new(Image::Local, Pdf::Uniparser);
    let mut api = Fake::default();
    api.response(202, br#"{"status":"waiting"}"#.to_vec());
    api.replies.push_back(Err(TIMEOUT));
    assert_eq!(sample.run(&mut api).unwrap_err(), TIMEOUT);
    assert!(api.pending.borrow().is_some());
    api.reply(json!({"status":"waiting","payment_pending":true}));
    api.reply(json!({"status":"success","objects":[{"page":0,"str":"新资料","confidence":0.88,"float_xyxy":[0.,0.,1.,1.]}]}));
    let pages = sample.run(&mut api).unwrap();
    assert_eq!(pages[0][0].text, "新资料");
    assert_eq!(api.sent.len(), 4);
    assert!(api.sent[0].headers().contains_key("X-API-Key"));
    let first = api.body(0);
    assert!(first.contains("document.pdf") && !first.contains("合成.pdf"));
    assert_eq!(api.body(1), api.body(3));
    assert!(api.pending.borrow().is_none());
    assert_eq!(db::list(sample.dir.path(), None).unwrap().len(), 1);
}

#[test]
fn vision_responses_sends_one_image_and_accepts_only_transcribed_text() {
    let mut sample = Sample::new(Image::Vision, Pdf::Local);
    let p = sample.dir.path();
    let mut cfg = load(p).unwrap();
    cfg.policy.endpoint = "https://mock.external.test/v1/responses".into();
    sample.job.engine = save(p, cfg).unwrap().policy.plan().image.unwrap();
    let mut api = Fake::default();
    api.reply(json!({"status":"completed","output":[
        {"type":"reasoning","text":"不是转录内容"},
        {"type":"message","content":[{"type":"output_text","text":"行一\n行二"}]}
    ]}));
    let rows = sample.run(&mut api).unwrap();
    assert_eq!(rows[0].len(), 2);
    assert_eq!(rows[0][1].text, "行二");
    assert_eq!(api.sent.len(), 1);
    assert_eq!(api.sent[0].url().path(), "/v1/responses");
    let request: Value = serde_json::from_str(&api.body(0)).unwrap();
    assert_eq!(request["store"], false);
    assert_eq!(
        request["input"][0]["content"][1],
        json!({"type":"input_image","image_url":"data:image/png;base64,cG5n"})
    );
}

#[test]
fn embedded_images_follow_document_consent_and_log_zero_on_block() {
    let mut sample = Sample::new(Image::Http, Pdf::Local);
    sample.path.set_extension("docx");
    sample.job.relative = "合成.docx".into();
    sample.job.embedded = true;
    let mut api = Fake::default();
    for mode in [Mode::Auto, Mode::Manual, Mode::Off] {
        let mut cfg = load(sample.dir.path()).unwrap();
        cfg.roots[0].mode = Some(mode);
        save(sample.dir.path(), cfg).unwrap();
        let weak = Arc::downgrade(&sample.consent);
        sample.consent.subscribe(move |notice| {
            if notice.closed {
                return true;
            }
            assert_eq!(mode, Mode::Manual);
            assert_eq!(notice.files[0].name, "合成.docx");
            weak.upgrade().unwrap().answer(notice.request_id, true)
        });
        api.reply(json!({"lines":[{"text":"图片测试","box":[1,2,12,23],"conf":0.96}]}));
        let response = sample.run(&mut api);
        let log = db::list(sample.dir.path(), None).unwrap();
        assert_eq!(log[0].mode, mode.code());
        if mode == Mode::Off {
            assert!(response.is_err());
            assert!(!log[0].ok);
            assert_eq!(log[0].files[0].pages, 0);
        } else {
            assert_eq!(response.unwrap()[0][0].text, "图片测试");
            assert!(log[0].ok);
        }
    }
    let mut cfg = load(sample.dir.path()).unwrap();
    cfg.roots[0].mode = Some(Mode::Auto);
    cfg.policy.global = Mode::Off;
    save(sample.dir.path(), cfg).unwrap();
    assert!(
        run(
            sample.dir.path(),
            &sample.consent,
            &sample.job,
            &sample.path,
            |_| panic!("关闭档不得渲染图片"),
            &mut api
        )
        .is_err()
    );
    let log = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(log.len(), 4);
    assert_eq!(log[0].mode, "off");
    let mut cfg = load(sample.dir.path()).unwrap();
    cfg.policy.global = Mode::Manual;
    save(sample.dir.path(), cfg).unwrap();
    let weak = Arc::downgrade(&sample.consent);
    sample.consent.subscribe(move |notice| {
        notice.closed || weak.upgrade().unwrap().answer(notice.request_id, false)
    });
    assert!(
        run(
            sample.dir.path(),
            &sample.consent,
            &sample.job,
            &sample.path,
            |_| panic!("拒绝后不得渲染图片"),
            &mut api
        )
        .is_err()
    );
    assert_eq!(api.sent.len(), 2);
}

#[test]
fn embedded_vision_and_standalone_http_use_their_own_engines_and_endpoints() {
    let mut sample = Sample::new(Image::Http, Pdf::Pages);
    let dir = sample.dir.path();
    let mut cfg = load(dir).unwrap();
    cfg.policy.embedded = Some(crate::ImageSettings {
        image: Image::Vision,
        endpoint: "https://office.example.test/v1/chat/completions".into(),
        model: "office".into(),
    });
    let plan = save(dir, cfg).unwrap().policy.plan();
    assert_eq!(plan.image, plan.pdf);
    assert_ne!(plan.embedded, plan.image);
    let mut api = Fake::default();
    for ext in ["png", "pdf"] {
        sample.path.set_extension(ext);
        sample.job.relative = format!("合成.{ext}");
        api.reply(json!({"lines":[{"text":"独立图片","box":[1,2,12,23],"conf":0.96}]}));
        assert_eq!(sample.run(&mut api).unwrap()[0][0].text, "独立图片");
        assert_eq!(
            api.sent.last().unwrap().url().host_str(),
            Some("mock.external.test")
        );
    }
    sample.path.set_extension("pptx");
    sample.job.relative = "合成.pptx".into();
    sample.job.embedded = true;
    assert_eq!(sample.run(&mut api).unwrap_err(), CHANGED);
    sample.job.engine = plan.embedded.unwrap();
    api.reply(json!({"choices":[{"message":{"content":"内嵌图片"}}]}));
    assert_eq!(sample.run(&mut api).unwrap()[0][0].text, "内嵌图片");
    assert_eq!(api.sent[2].url().host_str(), Some("office.example.test"));
    assert_eq!(
        serde_json::from_str::<Value>(&api.body(2)).unwrap()["model"],
        "office"
    );
    let mut cfg = load(dir).unwrap();
    cfg.policy.embedded = Some(crate::ImageSettings::default());
    let local = save(dir, cfg).unwrap().policy.plan();
    assert_eq!(local.pdf, plan.pdf);
    assert!(local.embedded.is_none());
    assert_eq!(sample.run(&mut api).unwrap_err(), CHANGED);
    assert_eq!(api.sent.len(), 3);
}

#[test]
fn embedded_only_config_preserves_egress_rules_and_validates_vision() {
    let dir = tempfile::tempdir().unwrap();
    store::create(dir.path(), []).unwrap();
    let mut cfg = load(dir.path()).unwrap();
    assert!(cfg.policy.embedded.as_ref().unwrap().image == Image::Local);
    cfg.policy.global = Mode::Manual;
    cfg.policy.embedded = Some(crate::ImageSettings {
        image: Image::Vision,
        endpoint: " https://office.example.test/v1/responses ".into(),
        model: " office ".into(),
    });
    let mut saved = save(dir.path(), cfg).unwrap();
    assert!(!saved.bypass);
    assert_eq!(saved.policy.global, Mode::Manual);
    let plan = saved.policy.plan();
    assert!(plan.embedded.is_some() && plan.image.is_none() && plan.pdf.is_none());
    let embedded = saved.policy.embedded.as_mut().unwrap();
    assert_eq!(embedded.model, "office");
    assert_eq!(
        embedded.endpoint,
        "https://office.example.test/v1/responses"
    );
    embedded.model.clear();
    assert!(save(dir.path(), saved).is_err());
}
