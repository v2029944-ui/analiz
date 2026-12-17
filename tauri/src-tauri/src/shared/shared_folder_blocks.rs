//! Optional block index for existing immutable snapshot files.
use super::*;
use std::io::BufWriter;

const MAGIC: &[u8; 8] = b"ANBLK001";
const BLOCK: usize = 64 * 1024;
const MAX_BLOCKS: u64 = 256 * 1024;

fn block_count(bytes: u64) -> u64 {
    bytes.div_ceil(BLOCK as u64)
}

fn index_path(folder: &Path, generation: u64) -> PathBuf {
    folder.join(format!("{PREFIX}{generation:020}.blocks"))
}

pub(super) fn remove_index(folder: &Path, generation: u64) -> Result<(), String> {
    match fs::remove_file(index_path(folder, generation)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(err),
    }
}

pub(super) fn publish_index(
    folder: &Path,
    generation: u64,
    digest: &[u8; 32],
    snapshot: &Path,
    offset: u64,
) -> Result<(), String> {
    let mut source = open_regular(snapshot)?;
    source.seek(SeekFrom::Start(offset)).map_err(err)?;
    let bytes = remaining(&mut source)?;
    if block_count(bytes) > MAX_BLOCKS {
        return Ok(());
    }
    let mut temporary = NamedTempFile::new_in(folder).map_err(err)?;
    let mut writer = BufWriter::new(temporary.as_file_mut());
    writer.write_all(MAGIC).map_err(err)?;
    writer.write_all(digest).map_err(err)?;
    writer.write_all(&bytes.to_le_bytes()).map_err(err)?;
    let mut buffer = vec![0; BLOCK];
    let mut left = bytes;
    while left != 0 {
        let length = left.min(BLOCK as u64) as usize;
        source.read_exact(&mut buffer[..length]).map_err(err)?;
        writer
            .write_all(&Sha256::digest(&buffer[..length]))
            .map_err(err)?;
        left -= length as u64;
    }
    writer.flush().map_err(err)?;
    drop(writer);
    temporary.as_file().sync_all().map_err(err)?;
    temporary
        .into_temp_path()
        .persist(index_path(folder, generation))
        .map_err(err)?;
    Ok(())
}

pub(super) struct BlockIndex {
    bytes: u64,
    hashes: Vec<[u8; 32]>,
}

impl BlockIndex {
    pub(super) fn read(
        folder: &Path,
        generation: u64,
        digest: &[u8; 32],
        bytes: u64,
    ) -> Result<Self, String> {
        let invalid = "Индекс блоков общей базы не соответствует снимку.";
        let count = block_count(bytes);
        if count > MAX_BLOCKS {
            return Err(invalid.into());
        }
        let mut file = open_regular(&index_path(folder, generation))?;
        if file.metadata().map_err(err)?.len() != 48 + count * 32 {
            return Err(invalid.into());
        }
        let mut header = [0; 48];
        file.read_exact(&mut header).map_err(err)?;
        if &header[..8] != MAGIC || &header[8..40] != digest || header[40..] != bytes.to_le_bytes()
        {
            return Err(invalid.into());
        }
        let mut hashes = vec![[0; 32]; count as usize];
        let mut reader = std::io::BufReader::new(file);
        for hash in &mut hashes {
            reader.read_exact(hash).map_err(err)?;
        }
        Ok(Self { bytes, hashes })
    }

    // The full snapshot digest is still the authority. The block index only
    // decides which ranges to fetch and which bytes can come from the old copy.
    pub(super) fn reconstruct(
        &self,
        prior: &mut File,
        source: &mut (impl Read + Seek),
        output: &mut impl Write,
        reset: Option<ResetAnchor>,
    ) -> Result<[u8; 32], String> {
        let offset = source.stream_position().map_err(err)?;
        let prior_bytes = prior.metadata().map_err(err)?.len();
        let mut buffer = vec![0; BLOCK];
        let mut hasher = snapshot_hasher(reset);
        for (index, expected) in self.hashes.iter().enumerate() {
            let start = index as u64 * BLOCK as u64;
            let length = (self.bytes - start).min(BLOCK as u64) as usize;
            let block = &mut buffer[..length];
            let local_match = start + length as u64 <= prior_bytes
                && prior
                    .seek(SeekFrom::Start(start))
                    .and_then(|_| prior.read_exact(block))
                    .is_ok()
                && <[u8; 32]>::from(Sha256::digest(&*block)) == *expected;
            if !local_match {
                source.seek(SeekFrom::Start(offset + start)).map_err(err)?;
                source.read_exact(block).map_err(err)?;
            }
            output.write_all(block).map_err(err)?;
            hasher.update(block);
        }
        Ok(hasher.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstruction_reads_only_changed_remote_blocks() {
        let mut prior = tempfile::tempfile().unwrap();
        let old = vec![7; BLOCK * 3];
        prior.write_all(&old).unwrap();
        let mut new = old.clone();
        new[BLOCK + 7] = 8;
        let index = BlockIndex {
            bytes: new.len() as u64,
            hashes: new
                .chunks(BLOCK)
                .map(|block| Sha256::digest(block).into())
                .collect(),
        };
        struct Counted {
            source: std::io::Cursor<Vec<u8>>,
            read: usize,
        }
        impl Read for Counted {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let count = self.source.read(out)?;
                self.read += count;
                Ok(count)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
                self.source.seek(position)
            }
        }
        let mut source = Counted {
            source: std::io::Cursor::new(new.clone()),
            read: 0,
        };
        let mut output = Vec::new();
        let digest = index
            .reconstruct(&mut prior, &mut source, &mut output, None)
            .unwrap();
        assert_eq!(source.read, BLOCK);
        assert_eq!(output, new);
        assert_eq!(digest, <[u8; 32]>::from(Sha256::digest(new)));
    }
}
