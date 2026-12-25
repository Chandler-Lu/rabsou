// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn result(pages: &[&str]) -> Value {
    let rows: Vec<_> = pages
        .iter()
        .enumerate()
        .map(|(i, s)| json!({"index":i,"text":s,"finish_reason":"stop"}))
        .collect();
    json!({"object":"ocr.result","purpose":"text_recognition","page_count":rows.len(),"pages":rows})
}

#[test]
fn tencent_uses_the_accurate_action_and_normalizes_pixels_and_confidence() {
    let sample = Sample::new(Image::Tencent, Pdf::Local);
    let mut api = Fake::default();
    api.reply(json!({"Response":{"TextDetections":[
        {"DetectedText":"倾斜","Confidence":78,"Polygon":[{"X":8,"Y":22},{"X":90,"Y":20},{"X":93,"Y":60},{"X":10,"Y":58}],
          "ItemPolygon":{"X":10,"Y":10,"Width":50,"Height":20}},
        {"DetectedText":"矩形","Confidence":100,"Polygon":[],"ItemPolygon":{"X":10,"Y":100,"Width":50,"Height":20}},
        {"DetectedText":"整页"},{"DetectedText":"  "}
    ]}}));
    let pages = sample.run(&mut api).unwrap();
    let rows = &pages[0];
    assert_eq!(rows.len(), 3);
    assert_eq!(
        (rows[0].text.as_str(), rows[0].rect, rows[0].conf),
        ("倾斜", [0.08, 0.10, 0.93, 0.30], 0.78)
    );
    assert_eq!(rows[1].rect, [0.1, 0.5, 0.6, 0.6]);
    assert_eq!(rows[2].rect, FULL);
    assert_eq!(sample.job.engine, "tencent-accurate");
    let req = &api.sent[0];
    assert_eq!(req.method(), "POST");
    assert_eq!(req.url().as_str(), "https://ocr.tencentcloudapi.com/");
    let headers = req.headers();
    assert_eq!(headers["Host"], "ocr.tencentcloudapi.com");
    assert_eq!(headers["X-TC-Action"], "GeneralAccurateOCR");
    assert_eq!(headers["X-TC-Version"], "2018-11-19");
    assert_eq!(headers["Content-Type"], "application/json; charset=utf-8");
    assert!(headers["Authorization"].is_sensitive());
    assert_eq!(api.body(0), r#"{"ImageBase64":"cG5n"}"#);
    let logs = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(logs.len(), 1);
    assert!(logs[0].ok);
    let audit = serde_json::to_string(&logs).unwrap();
    assert!(
        ["合成", "倾斜", "Signature", "ImageBase64"]
            .iter()
            .all(|s| !audit.contains(s))
    );
}

#[test]
fn tencent_business_errors_never_echo_the_response_or_mark_success() {
    let sample = Sample::new(Image::Tencent, Pdf::Local);
    let mut api = Fake::default();
    for (code, message) in [
        ("AuthFailure.SignatureFailure", AUTH),
        ("RequestLimitExceeded", LIMIT),
        ("ResourceUnavailable.InArrears", LIMIT),
        ("FailedOperation.ImageSizeTooLarge", TOO_BIG),
        ("FailedOperation.ImageNoText", "识别服务未返回文字"),
        ("FailedOperation.EngineRecognizeTimeout", TIMEOUT),
        ("FailedOperation.OcrFailed", FAILED),
    ] {
        api.reply(json!({"Response":{"Error":{"Code":code,"Message":"服务端详情"}}}));
        assert_eq!(sample.run(&mut api).unwrap_err(), message);
    }
    api.reply(json!({"Response":{"TextDetections":[{"DetectedText":"测试","Confidence":101}]}}));
    assert_eq!(sample.run(&mut api).unwrap_err(), BAD);
    let logs = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(logs.len(), api.sent.len());
    assert!(logs.iter().all(|entry| !entry.ok));
}

fn multipart(api: &mut Fake, i: usize, file: &str, mime: &str, payload: &str) {
    let req = &api.sent[i];
    assert_eq!(req.method(), "POST");
    assert_eq!(req.url().as_str(), "https://api.deepseek.com/v1/tools/ocr");
    let auth = &req.headers()["Authorization"];
    assert!(auth.is_sensitive() && auth.to_str().unwrap().starts_with("Bearer "));
    assert!(
        req.headers()["Content-Type"]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    assert_eq!(req.timeout(), Some(&Duration::from_secs(190)));
    let body = api.body(i);
    assert_eq!(body.matches("Content-Disposition:").count(), 2);
    assert!(body.contains("name=\"purpose\"\r\n\r\ntext_recognition\r\n"));
    assert!(body.contains(&format!("name=\"file\"; filename=\"{file}\"")));
    assert!(body.contains(&format!("Content-Type: {mime}\r\n\r\n{payload}\r\n")));
    assert!(!body.contains("合成"));
}

#[test]
fn deepseek_scans_send_one_image_and_keep_layout_without_markup() {
    let mut sample = Sample::new(Image::Deepseek, Pdf::Pages);
    sample.path.set_extension("pdf");
    sample.job.page = Some(1);
    let mut api = Fake::default();
    let content = concat!(
        "第一行\n<｜ref｜>标注区域<｜/ref｜><｜box｜>[[52,40,948,96]]<｜/box｜>\n",
        "<|ref|>多框<|/ref|> <|box|>[[30,200,150,290],[240,300,750,340]]<|/box|>",
        "<｜ref｜>坐标无效<｜/ref｜><｜box｜>[[1,1,1,5]]<｜/box｜>\n末行"
    );
    api.response(200, format!("\n\n  {}\n", result(&[content])).into_bytes());
    let pages = sample.run(&mut api).unwrap();
    assert_eq!(sample.job.engine, "deepseek-ocr");
    assert_eq!(pages.len(), 1);
    let rows = &pages[0];
    assert_eq!(
        rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
        ["第一行", "标注区域", "多框", "坐标无效", "末行"]
    );
    assert_eq!(rows[0].rect, FULL);
    assert_eq!(rows[1].rect, [0.052, 0.04, 0.948, 0.096]);
    assert_eq!(rows[2].rect, [0.03, 0.2, 0.75, 0.34]);
    assert_eq!(rows[3].rect, FULL);
    multipart(&mut api, 0, "page.png", "image/png", "png");
    assert_eq!(
        db::list(sample.dir.path(), None).unwrap()[0].files[0].pages,
        1
    );
}

#[test]
fn deepseek_whole_pdf_asks_once_then_sends_and_preserves_page_order() {
    let sample = Sample::new(Image::Deepseek, Pdf::Deepseek);
    let mut cfg = load(sample.dir.path()).unwrap();
    cfg.policy.global = Mode::Manual;
    assert_ne!(cfg.policy.plan().image, cfg.policy.plan().pdf);
    save(sample.dir.path(), cfg).unwrap();
    let weak = Arc::downgrade(&sample.consent);
    sample.consent.subscribe(move |notice| {
        if notice.closed {
            return true;
        }
        assert!(matches!(notice.purpose, Purpose::Pdf));
        assert_eq!(notice.files[0].pages, [2]);
        assert_eq!(notice.endpoint, service::DEEPSEEK);
        weak.upgrade().unwrap().answer(notice.request_id, true)
    });
    let mut api = Fake::default();
    api.reply(result(&["", "第二页\n合成行"]));
    let pages = run(
        sample.dir.path(),
        &sample.consent,
        &sample.job,
        &sample.path,
        |_| panic!("整份文件无需渲染"),
        &mut api,
    )
    .unwrap();
    assert_eq!(sample.job.engine, "deepseek-ocr-pdf");
    assert!(pages[0].is_empty());
    assert_eq!(pages[1][0].text, "第二页");
    assert_eq!(pages[1][1].text, "合成行");
    assert_eq!(api.sent.len(), 1);
    multipart(
        &mut api,
        0,
        "document.pdf",
        "application/pdf",
        "%PDF-1.7\nsample",
    );
    assert!(api.pending.borrow().is_none());
    assert!(api.accounts.borrow()[0].starts_with("pdf-"));
    let audit = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(audit[0].files[0].pages, 2);
    assert_eq!(audit[0].endpoint, "https://api.deepseek.com");
    assert_eq!(audit[0].mode, "manual");
    assert!(audit[0].ok);
}

#[test]
fn deepseek_checks_limits_and_rechecks_pdf_before_upload() {
    let mut sample = Sample::new(Image::Local, Pdf::Deepseek);
    let mut api = Fake::default();
    sample.job.pages = 1001;
    assert_eq!(sample.run(&mut api).unwrap_err(), TOO_BIG);
    sample.job.pages = 2;
    std::fs::write(&sample.path, b"changed").unwrap();
    assert_eq!(sample.run(&mut api).unwrap_err(), CHANGED);
    std::fs::File::create(&sample.path)
        .unwrap()
        .set_len(100 * 1024 * 1024 + 1)
        .unwrap();
    assert_eq!(sample.run(&mut api).unwrap_err(), TOO_BIG);
    assert!(api.sent.is_empty());
}

#[test]
fn deepseek_rejects_incomplete_misordered_and_failed_jobs() {
    let sample = Sample::new(Image::Local, Pdf::Deepseek);
    let mut api = Fake::default();
    let mut bad_index = result(&["第一", "第二"]);
    bad_index["pages"][1]["index"] = json!(0);
    let mut truncated = result(&["第一", "第二"]);
    truncated["pages"][1]["finish_reason"] = json!("length");
    let mut wrong_count = result(&["第一", "第二"]);
    wrong_count["page_count"] = json!(3);
    for (response, expected) in [
        (bad_index, BAD),
        (wrong_count, BAD),
        (result(&["缺页"]), BAD),
        (truncated, "识别结果已截断，未返回完整文字"),
        (
            json!({"error":{"code":"gateway_timeout_error","message":"服务端详情"}}),
            TIMEOUT,
        ),
        (json!({"error":{"message":"服务端详情"}}), FAILED),
    ] {
        api.reply(response);
        assert_eq!(sample.run(&mut api).unwrap_err(), expected);
    }
    assert!(
        db::list(sample.dir.path(), None)
            .unwrap()
            .iter()
            .all(|entry| !entry.ok)
    );
}
