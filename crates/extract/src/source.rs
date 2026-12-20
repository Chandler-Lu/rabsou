// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Extracted, Failure, Kind, PdfParser, RenderedPage};
use std::{
    fs::File,
    io::{Cursor, Read, Seek},
    path::Path,
};

/// 成员名仅用于判断格式。将缓冲区所有权交给解析器，避免按成员大小再次分配。
pub enum Source<'a> {
    Path(&'a Path),
    Bytes { name: &'a str, data: Vec<u8> },
}

pub(crate) trait Input: Read + Seek + Send {}
impl<T: Read + Seek + Send> Input for T {}

impl Source<'_> {
    pub(crate) fn name(&self) -> &Path {
        match self {
            Self::Path(path) => path,
            Self::Bytes { name, .. } => Path::new(name),
        }
    }

    pub(crate) fn reader(self) -> Result<Box<dyn Input>, Failure> {
        match self {
            Self::Path(path) => Ok(Box::new(File::open(path).map_err(|_| Failure::Io)?)),
            Self::Bytes { data, .. } => Ok(Box::new(Cursor::new(data))),
        }
    }

    /// 多留一个字节，供各格式决定截断或拒绝。
    pub(crate) fn prefix(self, limit: usize) -> Result<Vec<u8>, Failure> {
        match self {
            Self::Bytes { mut data, .. } => {
                data.truncate(limit + 1);
                Ok(data)
            }
            Self::Path(path) => {
                let mut bytes = Vec::new();
                File::open(path)
                    .and_then(|f| f.take((limit + 1) as u64).read_to_end(&mut bytes))
                    .map_err(|_| Failure::Io)?;
                Ok(bytes)
            }
        }
    }

    pub fn kind(&self, target: Option<&str>) -> Option<Kind> {
        match target {
            Some(ext) => Kind::for_extension(ext),
            None => Kind::for_path(self.name()),
        }
    }

    pub fn extract(
        self,
        target: Option<&str>,
        pdf: Option<&PdfParser>,
    ) -> Result<Extracted, Failure> {
        self.extract_with_pictures(target, pdf, true)
    }

    pub fn extract_with_pictures(
        self,
        target: Option<&str>,
        pdf: Option<&PdfParser>,
        collect_pictures: bool,
    ) -> Result<Extracted, Failure> {
        let kind = self.kind(target).ok_or(Failure::Unsupported)?;
        if kind == Kind::Iwork {
            return crate::iwork::read(self, target, pdf);
        }
        if matches!(&self, Self::Path(path) if !path.is_file()) {
            return Err(Failure::Io);
        }
        if kind == Kind::Pdf {
            return pdf.ok_or(Failure::Unsupported)?.extract_source(self);
        }
        crate::read_source(self, kind, target, collect_pictures)
    }

    pub fn render(
        self,
        image: bool,
        pdf: Option<&PdfParser>,
        page: u32,
        scale: f32,
    ) -> Result<RenderedPage, Failure> {
        if image
            && self
                .name()
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(crate::heif::matches)
        {
            return crate::heif::render(self.reader()?, page);
        }
        if image {
            crate::render_image(self.reader()?, page)
        } else {
            pdf.ok_or(Failure::Unsupported)?
                .render_source(self, page, scale)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_name_is_only_a_hint() {
        let member = |name| Source::Bytes {
            name,
            data: "<h1>成员</h1>".as_bytes().to_vec(),
        };
        assert_eq!(
            member("目录/Makefile")
                .extract(None, None)
                .unwrap()
                .document
                .text,
            "<h1>成员</h1>"
        );
        assert_eq!(
            member("目录/正文.HTM")
                .extract(None, None)
                .unwrap()
                .document
                .text,
            "成员"
        );
        assert_eq!(
            member("目录/正文.custom")
                .extract(Some("html"), None)
                .unwrap()
                .document
                .text,
            "成员"
        );
        assert_eq!(
            member("目录/正文.custom").extract(None, None).unwrap_err(),
            Failure::Unsupported
        );
        assert!(member("图片.png").extract(None, None).unwrap().pages[0].needs_ocr);
        assert_eq!(
            member("文件.docm").extract(None, None).unwrap_err(),
            Failure::Corrupt
        );
        assert_eq!(member("正文.txt").prefix(2).unwrap().len(), 3);
    }
}
