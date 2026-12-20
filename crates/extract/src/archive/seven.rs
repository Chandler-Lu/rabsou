// SPDX-License-Identifier: AGPL-3.0-only
//! 固实块内的成员共享压缩流。只启动有目标成员的块，按顺序消费一次。
use super::{Entry, Failure, Input, MAX_MEMBERS, MAX_TOTAL, limit, read_member, safe_name};
use sevenz_rust2::{Archive, BlockDecoder, EncoderMethod, Error, NtTime, Password};
use std::io;

const MEMORY_KIB: usize = 256 * 1024;

fn failure(error: Error) -> Failure {
    match error {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => Failure::Password,
        Error::UnsupportedCompressionMethod(name)
            if name == EncoderMethod::AES256_SHA256.name() =>
        {
            Failure::Password
        }
        Error::MaxMemLimited { .. } => Failure::Limit,
        Error::UnsupportedCompressionMethod(_) | Error::Unsupported(_) => Failure::Unsupported,
        _ => Failure::Corrupt,
    }
}

pub(super) struct Seven {
    archive: Archive,
    source: Box<dyn Input>,
}

impl Seven {
    pub(super) fn open(mut source: Box<dyn Input>) -> Result<Self, Failure> {
        let archive = Archive::read_with_memory_limit(&mut source, &Password::empty(), MEMORY_KIB)
            .map_err(failure)?;
        Ok(Self { archive, source })
    }

    pub(super) fn entries(&self) -> (Vec<Entry>, bool) {
        let a = &self.archive;
        let mut entries = Vec::new();
        let mut total = 0u64;
        let mut stopped = None;
        let offsets = a.stream_map.block_first_pack_stream_index();
        for (index, file) in a.files.iter().take(MAX_MEMBERS).enumerate() {
            let block = a.stream_map.file_block_index[index];
            let compressed = block.map_or(0, |b| {
                let start = offsets[b];
                let end = offsets.get(b + 1).copied().unwrap_or(a.pack_sizes().len());
                a.pack_sizes()[start..end]
                    .iter()
                    .copied()
                    .fold(0u64, u64::saturating_add)
            });
            total = total.saturating_add(file.size);
            // 不能跳过固实流中间的超限项再读后续成员。独立块仍可继续。
            if block.is_some() && limit(file.size, compressed, total) {
                stopped = block;
            }
            if file.is_directory || file.is_anti_item || file.windows_attributes & 0x400 != 0 {
                continue;
            }
            let Some(name) = safe_name(&file.name) else {
                continue;
            };
            let encrypted = a.is_file_encrypted(index);
            let failure = if encrypted {
                Some(Failure::Password)
            } else if total > MAX_TOTAL || (block.is_some() && block == stopped) {
                Some(Failure::Limit)
            } else {
                None
            };
            let mtime = if file.has_last_modified_date {
                (u64::from(file.last_modified_date) / 10_000) as i64
                    - (u64::from(NtTime::UNIX_EPOCH) / 10_000) as i64
            } else {
                0
            };
            entries.push(Entry {
                index,
                name,
                size: file.size,
                compressed,
                crc: file.crc as u32,
                mtime,
                encrypted,
                failure,
                total_exceeded: total > MAX_TOTAL,
            });
        }
        (entries, a.files.len() > MAX_MEMBERS)
    }

    pub(super) fn selected(
        &mut self,
        wanted: &[Entry],
        mut emit: impl FnMut(Result<Vec<u8>, Failure>) -> io::Result<()>,
    ) -> io::Result<()> {
        let a = &self.archive;
        let mut pending = wanted.iter().peekable();
        let password = Password::empty();
        while let Some(entry) = pending.peek() {
            let Some(block) = a.stream_map.file_block_index[entry.index] else {
                pending.next();
                emit(Ok(Vec::new()))?;
                continue;
            };
            let mut index = a.stream_map.block_first_file_index[block];
            let decoder = BlockDecoder::new_with_memory_limit(
                1,
                MEMORY_KIB,
                block,
                a,
                &password,
                &mut self.source,
            );
            let mut write_error = None;
            let result = decoder.for_each_entries(&mut |_, reader| {
                let n = index;
                index += 1;
                let Some(target) = pending.peek() else {
                    return Ok(false);
                };
                if target.index == n {
                    let data = read_member(reader, target.size);
                    pending.next();
                    if let Err(err) = emit(data) {
                        write_error = Some(err);
                        return Ok(false);
                    }
                }
                Ok(pending
                    .peek()
                    .is_some_and(|next| a.stream_map.file_block_index[next.index] == Some(block)))
            });
            if let Some(err) = write_error {
                return Err(err);
            }
            let reason = result.err().map_or(Failure::Corrupt, failure);
            while pending
                .peek()
                .is_some_and(|next| a.stream_map.file_block_index[next.index] == Some(block))
            {
                pending.next();
                emit(Err(reason))?;
            }
        }
        Ok(())
    }
}
