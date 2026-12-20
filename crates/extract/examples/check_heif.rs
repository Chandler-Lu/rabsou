// SPDX-License-Identifier: AGPL-3.0-only
//! 合成图上红下蓝，核对主图方向、尺寸和内存输入。
use extract::Source;
use std::{fs, path::PathBuf};

fn main() -> Result<(), extract::Failure> {
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let mut public = 0;
    for path in std::env::args_os().skip(2) {
        let page = Source::Path(&PathBuf::from(path)).render(true, None, 0, 1.)?;
        let image = image::load_from_memory(&page.webp).unwrap().into_rgb8();
        assert_eq!(page.count, 1);
        assert!(image.width().max(image.height()) <= 4000);
        assert!(image.pixels().any(|pixel| pixel.0 != [255; 3]));
        public += 1;
    }
    println!("公开样本主图={public}");
    for i in 0..20 {
        let ext = if i < 10 { "heic" } else { "heif" };
        let name = format!("{i}.{ext}");
        let path = root.join(&name);
        let page = Source::Path(&path).render(true, None, 0, 1.).unwrap();
        let bytes = Source::Bytes {
            name: &name,
            data: fs::read(path).unwrap(),
        }
        .render(true, None, 0, 1.)
        .unwrap();
        assert_eq!(page.count, 1);
        assert!(page.webp == bytes.webp);
        let image = image::load_from_memory(&page.webp).unwrap().into_rgb8();
        assert_eq!(
            image.dimensions(),
            if i % 2 == 0 { (800, 480) } else { (480, 800) }
        );
        assert!(image[(64, 16)][0] > 220 && image[(64, 16)][2] < 30);
        assert!(
            image[(64, image.height() - 16)][2] > 220 && image[(64, image.height() - 16)][0] < 30
        );
    }
    println!("主图=20 尺寸与方向一致=20 路径和内存渲染相同=20");
    Ok(())
}
