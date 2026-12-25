// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn success(pages: &[&str]) -> Value {
    let results: Vec<_> = pages
        .iter()
        .map(|text| {
            json!({
                "FileParseExitCode":1, "ParsedText":text, "TextOverlay":null
            })
        })
        .collect();
    json!({"IsErroredOnProcessing":false, "OCRExitCode":1, "ParsedResults":results})
}

#[test]
fn ocr_space_uploads_one_png_and_preserves_mixed_script_spacing() {
    let sample = Sample::new(Image::OcrSpace, Pdf::Pages);
    let mut api = Fake::default();
    api.reply(
        json!({"IsErroredOnProcessing":false,"OCRExitCode":"1","ParsedResults":[{
            "FileParseExitCode":"1","ParsedText":"中文 A1\r\n\r\n无坐标\r\n",
            "TextOverlay":{"HasOverlay":true,"Lines":[
                {"Words":[
                    {"WordText":"中","Left":10,"Top":21,"Width":9,"Height":12},
                    {"WordText":"文","Left":21,"Top":20,"Width":10,"Height":15},
                    {"WordText":"A1","Left":34,"Top":25,"Width":16,"Height":15}
                ]},
                {"Words":[]}
            ]}
        }]}),
    );
    let output = sample.run(&mut api).unwrap();
    assert_eq!(output[0].len(), 2);
    assert_eq!(output[0][0].text, "中文 A1");
    assert_eq!(output[0][0].rect, [0.1, 0.1, 0.5, 0.2]);
    assert_eq!(output[0][1].rect, FULL);
    assert_eq!(api.sent.len(), 1);
    let request = &api.sent[0];
    assert_eq!(request.method(), "POST");
    assert_eq!(request.url().as_str(), "https://api.ocr.space/parse/image");
    assert!(request.headers()["apikey"].is_sensitive());
    assert!(!request.headers().contains_key("Authorization"));
    let body = api.body(0);
    for (name, value) in [
        ("language", "auto"),
        ("OCREngine", "2"),
        ("isOverlayRequired", "true"),
    ] {
        assert!(body.contains(&format!("name=\"{name}\"\r\n\r\n{value}\r\n")));
    }
    assert!(body.contains("name=\"file\"; filename=\"page.png\""));
    assert!(body.contains("Content-Type: image/png\r\n\r\npng\r\n"));
    assert!(!body.contains("apikey") && !body.contains("合成"));
    let audit = db::list(sample.dir.path(), None).unwrap();
    assert_eq!(audit[0].endpoint, "https://api.ocr.space");
    assert!(audit[0].ok && audit[0].files[0].pages == 1);
}

#[test]
fn ocr_space_whole_pdf_checks_free_limits_before_sending() {
    let mut sample = Sample::new(Image::OcrSpace, Pdf::OcrSpace);
    let mut api = Fake::default();
    api.reply(success(&["第一", "第二"]));
    let pages = sample.run(&mut api).unwrap();
    assert_eq!(pages[1][0].text, "第二");
    assert_eq!(pages[1][0].rect, FULL);
    let body = api.body(0);
    assert!(body.contains("name=\"file\"; filename=\"document.pdf\""));
    assert!(body.contains("Content-Type: application/pdf\r\n\r\n%PDF-1.7\nsample"));
    assert!(body.contains("name=\"isOverlayRequired\"\r\n\r\nfalse"));
    assert_eq!(
        db::list(sample.dir.path(), None).unwrap()[0].files[0].pages,
        2
    );
    sample.job.pages = 4;
    assert_eq!(sample.run(&mut api).unwrap_err(), TOO_BIG);
    sample.job.pages = 3;
    std::fs::File::create(&sample.path)
        .unwrap()
        .set_len(1024 * 1024 + 1)
        .unwrap();
    assert_eq!(sample.run(&mut api).unwrap_err(), TOO_BIG);
    assert_eq!(api.sent.len(), 1);
}

#[test]
fn ocr_space_rejects_partial_or_failed_pages_even_on_http_success() {
    let sample = Sample::new(Image::Local, Pdf::OcrSpace);
    let mut api = Fake::default();
    let mut failed = success(&["第一", "第二"]);
    failed["ParsedResults"][1]["FileParseExitCode"] = json!("-20");
    let mut partial = success(&["第一", "第二"]);
    partial["OCRExitCode"] = json!(2);
    for (data, message) in [
        (failed, TIMEOUT),
        (partial, INCOMPLETE),
        (success(&["缺页"]), INCOMPLETE),
        (
            json!({"IsErroredOnProcessing":true,"ErrorMessage":["Invalid API key"]}),
            AUTH,
        ),
        (
            json!({"IsErroredOnProcessing":true,"ErrorMessage":"File size limit exceeded"}),
            TOO_BIG,
        ),
        (
            json!({"IsErroredOnProcessing":true,"ErrorMessage":"服务端详情"}),
            FAILED,
        ),
        (json!({"OCRExitCode":1}), BAD),
    ] {
        api.reply(data);
        assert_eq!(sample.run(&mut api).unwrap_err(), message);
    }
    assert!(
        db::list(sample.dir.path(), None)
            .unwrap()
            .iter()
            .all(|entry| !entry.ok)
    );
}

#[test]
fn ocr_space_pro_destinations_are_isolated_and_stale_jobs_are_refused() {
    let mut sample = Sample::new(Image::OcrSpace, Pdf::OcrSpace);
    let mut cfg = load(sample.dir.path()).unwrap();
    let policy = &mut cfg.policy;
    let original = policy.plan();
    let image = "https://image-fixture.ocr.space/parse/image";
    let pdf = "https://pdf-fixture.ocr.space/Parse/Image";
    policy.endpoint = image.into();
    policy.pdf_endpoint = pdf.into();
    policy.embedded = Some(crate::ImageSettings {
        image: Image::OcrSpace,
        endpoint: image.into(),
        ..Default::default()
    });
    let cfg = save(sample.dir.path(), cfg).unwrap();
    let plan = cfg.policy.plan();
    assert_ne!(plan.image, original.image);
    assert_ne!(plan.pdf, original.pdf);
    let mut api = Fake::default();
    assert_eq!(sample.run(&mut api).unwrap_err(), CHANGED);
    assert!(api.accounts.borrow().is_empty());
    sample.job.engine = plan.pdf.unwrap();
    sample.job.pages = 4;
    api.reply(success(&["一", "二", "三", "四"]));
    assert_eq!(sample.run(&mut api).unwrap().len(), 4);
    assert_eq!(api.sent[0].url().as_str(), pdf);
    sample.path.set_extension("png");
    sample.job.page = Some(0);
    sample.job.engine = plan.image.unwrap();
    for embedded in [false, true] {
        sample.job.embedded = embedded;
        api.reply(success(&["合成"]));
        sample.run(&mut api).unwrap();
    }
    assert_eq!(api.sent[1].url().as_str(), image);
    assert_eq!(api.sent[2].url().as_str(), image);
    let accounts = api.accounts.borrow();
    assert_ne!(accounts[0], accounts[1]);
    assert_ne!(accounts[1], accounts[2]);
    assert!(accounts[2].starts_with("embedded-ocrspace-"));
}

#[test]
fn ocr_space_only_accepts_official_https_upload_endpoints() {
    for address in [
        "http://api.ocr.space/parse/image",
        "https://api.ocr.space.test/parse/image",
        "https://api.ocr.space:9443/parse/image",
        "https://api.ocr.space/parse/imageurl",
        "https://api.ocr.space/parse/image?x=y",
        "https://notocr.space/parse/image",
        "https://other.test@api.ocr.space/parse/image",
        "https://api.ocr.space/parse/image#x",
    ] {
        for pdf in [true, false] {
            let mut policy = Policy::default();
            if pdf {
                policy.pdf = Pdf::OcrSpace;
                policy.pdf_endpoint = address.to_owned();
            } else {
                policy.image = Image::OcrSpace;
                policy.endpoint = address.to_owned();
            }
            assert!(policy.normalize().is_err());
        }
    }
    let mut free = " https://api.ocr.space/Parse/Image ".to_owned();
    service::normalize_space(&mut free).unwrap();
    assert!(free.is_empty());
}
