// SPDX-License-Identifier: AGPL-3.0-only
//! 一份文档独占一条解析管道。先收摘要，缓存未命中才请求像素。
use super::{Failure, PageRequest, Pool, Process, checked_file};
use ocr::RgbImage;
use std::io::{self, Read, Write};
use std::sync::atomic::AtomicBool;

type Digest = Option<[u8; 32]>;
#[derive(serde::Serialize, serde::Deserialize)]
enum Header {
    Picture {
        ordinal: u32,
        hash: Result<Digest, Failure>,
        width: u32,
        height: u32,
        shown: bool,
    },
    End,
}

fn shown(width: u32, height: u32) -> bool {
    (width == 0 || width >= 16) && (height == 0 || height >= 16)
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(super) fn write_rgb(out: &mut impl Write, image: &RgbImage) -> io::Result<()> {
    ipc::send(out, &Ok::<_, Failure>(image.dimensions()))?;
    out.write_all(image.as_raw())?;
    out.flush()
}

pub(super) fn read_rgb(input: &mut impl Read) -> io::Result<Result<RgbImage, Failure>> {
    let size: Result<(u32, u32), Failure> = ipc::receive(input)?;
    let (width, height) = match size {
        Ok(size) => size,
        Err(e) => return Ok(Err(e)),
    };
    if width.min(height) == 0 || width.max(height) > 4000 {
        return Err(invalid());
    }
    let mut image = RgbImage::new(width, height);
    input.read_exact(&mut image)?;
    Ok(Ok(image))
}

pub(super) fn respond(
    request: &PageRequest,
    start: u32,
    end: u32,
    input: &mut impl Read,
    out: &mut impl Write,
) -> io::Result<()> {
    if end > 200 || start >= end {
        return Err(invalid());
    }
    let ext = request
        .target
        .as_deref()
        .or_else(|| request.path.extension()?.to_str())
        .unwrap_or_default();
    let sources = checked_file(request)
        .and_then(|file| extract::Pictures::open(file, &ext.to_ascii_lowercase()));
    for ordinal in start..end {
        let bytes = sources
            .as_ref()
            .map_err(|e| *e)
            .and_then(|s| s.get(ordinal));
        let hash: Result<Digest, Failure> = bytes
            .as_deref()
            .map_err(|e| *e)
            .and_then(|data| Ok(extract::useful_picture(data)?.then(|| blake3::hash(data).into())));
        let (width, height) = sources.as_ref().map_or((0, 0), |p| p.dimensions(ordinal));
        ipc::send(
            out,
            &Header::Picture {
                ordinal,
                hash,
                width,
                height,
                shown: shown(width, height),
            },
        )?;
        if matches!(hash, Ok(Some(_))) && ipc::receive::<bool>(input)? {
            match extract::picture_rgb(&bytes.unwrap()) {
                Ok(image) => write_rgb(out, &image)?,
                Err(error) => ipc::send(out, &Err::<(u32, u32), _>(error))?,
            }
        }
    }
    ipc::send(out, &Header::End)
}

pub struct PictureReader {
    request: PageRequest,
    end: u32,
    next: u32,
    child: Option<Process>,
    pending: bool,
}

impl PictureReader {
    pub fn new(request: PageRequest, count: usize) -> Self {
        Self {
            request,
            end: count.min(200) as u32,
            next: 0,
            child: None,
            pending: false,
        }
    }

    /// 请求下一张摘要即表示跳过上一张。子进程中断后从指定序号续读。
    pub fn inspect(&mut self, ordinal: u32) -> Result<Digest, Failure> {
        if ordinal >= self.end {
            return Err(Failure::Limit);
        }
        if self.next != ordinal {
            self.child = None;
        }
        let open = self.child.is_none();
        if open {
            self.child = Some(Process::start("--parser").map_err(|_| Failure::Io)?);
        }
        let result = Pool::default().supervise(
            self.child.as_mut().unwrap(),
            &AtomicBool::new(false),
            |input, output| {
                if open {
                    ipc::send(input, &(&self.request, ordinal, self.end))?;
                } else if self.pending {
                    ipc::send(input, &false)?;
                }
                let Header::Picture {
                    ordinal: id,
                    hash,
                    shown,
                    ..
                } = ipc::receive(output)?
                else {
                    return Err(invalid());
                };
                if id != ordinal {
                    return Err(invalid());
                }
                if !shown && matches!(hash, Ok(Some(_))) {
                    ipc::send(input, &false)?;
                    return Ok(Ok(None));
                }
                Ok(hash)
            },
        );
        self.next = ordinal + 1;
        self.pending = matches!(result, Ok(Some(_)));
        self.finish(result)
    }

    pub fn pixels(&mut self) -> Result<RgbImage, Failure> {
        if !std::mem::take(&mut self.pending) {
            return Err(Failure::Empty);
        }
        let result = Pool::default().supervise(
            self.child.as_mut().ok_or(Failure::Crashed)?,
            &AtomicBool::new(false),
            |input, output| {
                ipc::send(input, &true)?;
                read_rgb(output)
            },
        );
        self.finish(result)
    }

    fn finish<T>(&mut self, result: Result<T, Failure>) -> Result<T, Failure> {
        if matches!(result, Err(Failure::Crashed | Failure::Timeout)) {
            self.child = None;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decorations_use_display_dimensions_and_keep_unknown_sizes() {
        assert!(!shown(15, 100));
        assert!(!shown(50, 1));
        assert!(shown(16, 16));
        assert!(shown(0, 0));
    }

    #[test]
    fn rejects_bad_pixel_lengths_before_decoding() {
        for size in [(0, 1), (1, 4001), (u32::MAX, u32::MAX), (1, 1)] {
            let mut frame = Vec::new();
            ipc::send(&mut frame, &Ok::<_, Failure>(size)).unwrap();
            assert!(read_rgb(&mut &frame[..]).is_err());
        }
        let mut frame = Vec::new();
        let image = RgbImage::from_raw(1, 1, vec![1, 2, 255]).unwrap();
        write_rgb(&mut frame, &image).unwrap();
        assert_eq!(read_rgb(&mut &frame[..]).unwrap().unwrap(), image);
    }
}
