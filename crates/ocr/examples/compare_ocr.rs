// SPDX-License-Identifier: AGPL-3.0-only
//! 本地评测工具。参数为模型数据目录和成对的 PNG、UTF-8 校对文本目录。
//! 仅输出汇总计数，图片名、校对内容和预测结果都留在本机内存中。
use ocr::{Recognizer, RgbImage, models::Model};
use std::{collections::HashMap, fs, path::Path, process::ExitCode, time::Instant};

fn grams(value: &str) -> HashMap<[char; 4], usize> {
    let chars = value
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<Vec<_>>();
    let mut counts = HashMap::new();
    for part in chars.windows(4) {
        *counts.entry(part.try_into().unwrap()).or_default() += 1;
    }
    counts
}

fn matched(expected: &str, actual: &str) -> (usize, usize) {
    let gold = grams(expected);
    let prediction = grams(actual);
    let total = gold.values().sum();
    let found = gold
        .into_iter()
        .map(|(part, n)| n.min(prediction.get(&part).copied().unwrap_or_default()))
        .sum();
    (found, total)
}

fn model(data: &Path, det: Model, rec: Model) -> Option<Recognizer> {
    let [det, _, _] = det.verified(data)?;
    let [_, rec, dict] = rec.verified(data)?;
    Recognizer::custom(
        fs::read(det).ok()?,
        fs::read(rec).ok()?,
        &fs::read(dict).ok()?,
        false,
    )
    .ok()
}

fn decode(path: &Path) -> Option<RgbImage> {
    let mut input = image::ImageReader::open(path).ok()?;
    input.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4000);
    limits.max_image_height = Some(4000);
    limits.max_alloc = Some(192_000_000);
    input.limits(limits);
    let mut image = input.decode().ok()?.into_rgba8();
    for pixel in image.pixels_mut() {
        let a = u16::from(pixel[3]);
        for x in &mut pixel.0[..3] {
            *x = 255 - ((255 - u16::from(*x)) * a / 255) as u8;
        }
    }
    Some(image::DynamicImage::ImageRgba8(image).into_rgb8())
}

fn evaluate() -> Option<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let [data, dir] = args.as_slice() else {
        return None;
    };
    let mut paths = Vec::new();
    for item in fs::read_dir(dir).ok()? {
        let item = item.ok()?;
        if item.file_type().ok()?.is_file()
            && item
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            paths.push(item.path());
        }
    }
    paths.sort();
    let first = paths.first()?;
    let mut baseline = 0;
    for (label, detector, recognizer) in [
        ("高精度", Model::Medium, Model::Medium),
        ("轻量", Model::Small, Model::Small),
        ("混合", Model::Small, Model::Medium),
    ] {
        let engine = model(Path::new(data), detector, recognizer)?;
        engine.rgb(decode(first)?).ok()?;
        let (mut hits, mut total) = (0usize, 0usize);
        let mut times = vec![];
        for path in &paths {
            let expected = fs::read_to_string(path.with_extension("txt")).ok()?;
            let image = decode(path)?;
            let start = Instant::now();
            let lines = engine.rgb(image).ok()?;
            times.push(start.elapsed().as_micros());
            let actual = lines.into_iter().map(|line| line.text).collect::<String>();
            let (a, b) = matched(&expected, &actual);
            if b == 0 {
                return None;
            }
            hits += a;
            total += b;
        }
        times.sort();
        println!(
            "{label} 图片={} 四字命中={hits}/{total} 召回={:.3}% 总耗时={}ms 中位数={}ms P95={}ms",
            times.len(),
            100. * hits as f64 / total as f64,
            times.iter().sum::<u128>() / 1000,
            times[times.len() / 2] / 1000,
            times[(95 * times.len()).div_ceil(100) - 1] / 1000
        );
        if detector == Model::Medium {
            baseline = hits;
        }
        if detector != recognizer && baseline > 0 {
            println!(
                "混合相对高精度召回={:.3}%",
                100. * hits as f64 / baseline as f64
            );
        }
    }
    Some(())
}

fn main() -> ExitCode {
    if evaluate().is_none() {
        eprintln!("评测未完成，请核对模型、运行库、图片尺寸和同名校对文本。");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[test]
fn recall_counts_repeats_once_per_occurrence_and_ignores_spacing() {
    assert_eq!(matched("高温电解液", "高温\n电解液"), (2, 2));
    assert_eq!(matched("甲甲甲甲甲", "甲甲甲甲"), (1, 2));
    assert_eq!(matched("甲乙丙丁", "甲乙丙丁甲乙丙丁"), (1, 1));
    assert_eq!(matched("甲乙丙丁", "甲乙丙戊"), (0, 1));
}
