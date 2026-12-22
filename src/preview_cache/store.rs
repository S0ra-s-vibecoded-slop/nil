use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::Path,
};

const CACHE_MAGIC: &[u8; 8] = b"NILPRV01";
const HEADER_LEN: usize = 32;
const BLOCK_TABLE_ENTRY_LEN: usize = 16;
const INDEX_ENTRY_FIXED_LEN: usize = 12;
const BLOCK_TARGET_BYTES: usize = 64 * 1024;
const COMPRESSION_LEVEL: i32 = 3;
const MAX_BLOCKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 5_000_000;

pub(super) fn cache_is_current(path: &Path, expected_fingerprint: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0_u8; HEADER_LEN];
    if file.read_exact(&mut header).is_err() || &header[..8] != CACHE_MAGIC {
        return false;
    }
    read_u64_at(&header, 8).ok() == Some(expected_fingerprint)
}

pub(super) fn serialize_cache(
    fingerprint: u64,
    packages: &BTreeMap<String, String>,
) -> Result<Vec<u8>, String> {
    let mut blocks = Vec::<Vec<u8>>::new();
    let mut entries = Vec::new();
    let mut current = Vec::new();
    for (key, text) in packages {
        let bytes = text.as_bytes();
        if !current.is_empty()
            && current.len() + bytes.len() > BLOCK_TARGET_BYTES
        {
            blocks.push(std::mem::take(&mut current));
        }
        let block_id = u32::try_from(blocks.len())
            .map_err(|_| "too many preview cache blocks".to_string())?;
        let raw_offset = u32::try_from(current.len())
            .map_err(|_| "preview cache block too large".to_string())?;
        let text_len = u32::try_from(bytes.len())
            .map_err(|_| "package preview text too long".to_string())?;
        let key_len = u16::try_from(key.len())
            .map_err(|_| "package name too long".to_string())?;
        entries.push(CacheIndexEntry {
            key: key.clone(),
            key_len,
            block_id,
            raw_offset,
            text_len,
        });
        current.extend_from_slice(bytes);
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    let index_len = entries
        .iter()
        .try_fold(0_usize, |sum, entry| {
            sum.checked_add(
                2 + usize::from(entry.key_len) + INDEX_ENTRY_FIXED_LEN,
            )
        })
        .ok_or_else(|| "preview cache index overflow".to_string())?;
    let blocks_len = u32::try_from(blocks.len())
        .map_err(|_| "too many preview cache blocks".to_string())?;
    let entries_len = u32::try_from(entries.len())
        .map_err(|_| "too many preview cache entries".to_string())?;
    let index_len_u64 = u64::try_from(index_len)
        .map_err(|_| "preview cache index too large".to_string())?;
    let table_len = blocks
        .len()
        .checked_mul(BLOCK_TABLE_ENTRY_LEN)
        .ok_or_else(|| "preview cache block table overflow".to_string())?;
    let data_start = HEADER_LEN
        .checked_add(table_len)
        .and_then(|value| value.checked_add(index_len))
        .ok_or_else(|| "preview cache size overflow".to_string())?;
    let mut offset = u64::try_from(data_start)
        .map_err(|_| "preview cache too large".to_string())?;

    let mut block_table = Vec::with_capacity(blocks.len());
    let mut compressed_blocks = Vec::with_capacity(blocks.len());
    for block in &blocks {
        let raw_len = u32::try_from(block.len())
            .map_err(|_| "preview cache block too large".to_string())?;
        let compressed =
            zstd::stream::encode_all(block.as_slice(), COMPRESSION_LEVEL)
                .map_err(|err| {
                    format!("failed to compress preview cache: {err}")
                })?;
        let compressed_len = u32::try_from(compressed.len())
            .map_err(|_| "compressed preview block too large".to_string())?;
        block_table.push((offset, compressed_len, raw_len));
        offset = offset
            .checked_add(u64::from(compressed_len))
            .ok_or_else(|| "preview cache size overflow".to_string())?;
        compressed_blocks.push(compressed);
    }

    let mut bytes = Vec::with_capacity(usize::try_from(offset).unwrap_or(0));
    bytes.extend_from_slice(CACHE_MAGIC);
    bytes.extend_from_slice(&fingerprint.to_le_bytes());
    bytes.extend_from_slice(&blocks_len.to_le_bytes());
    bytes.extend_from_slice(&entries_len.to_le_bytes());
    bytes.extend_from_slice(&index_len_u64.to_le_bytes());
    for (block_offset, compressed_len, raw_len) in block_table {
        bytes.extend_from_slice(&block_offset.to_le_bytes());
        bytes.extend_from_slice(&compressed_len.to_le_bytes());
        bytes.extend_from_slice(&raw_len.to_le_bytes());
    }
    for entry in &entries {
        bytes.extend_from_slice(&entry.key_len.to_le_bytes());
        bytes.extend_from_slice(entry.key.as_bytes());
        bytes.extend_from_slice(&entry.block_id.to_le_bytes());
        bytes.extend_from_slice(&entry.raw_offset.to_le_bytes());
        bytes.extend_from_slice(&entry.text_len.to_le_bytes());
    }
    for block in compressed_blocks {
        bytes.extend_from_slice(&block);
    }
    Ok(bytes)
}

struct CacheIndexEntry {
    key: String,
    key_len: u16,
    block_id: u32,
    raw_offset: u32,
    text_len: u32,
}

struct BlockMeta {
    offset: usize,
    compressed_len: usize,
    raw_len: usize,
}

struct IndexEntry {
    key_start: usize,
    key_len: usize,
    block_id: usize,
    raw_offset: usize,
    text_len: usize,
}

pub(super) struct CacheData {
    data: Vec<u8>,
    blocks: Vec<BlockMeta>,
    entries: Vec<IndexEntry>,
    index_start: usize,
}

impl CacheData {
    pub(super) fn lookup(&self, package: &str) -> Option<String> {
        let key = package.as_bytes();
        let mut low = 0_usize;
        let mut high = self.entries.len();
        while low < high {
            let mid = low + (high - low) / 2;
            let entry = &self.entries[mid];
            let start = self.index_start + entry.key_start;
            let found = &self.data[start..start + entry.key_len];
            match found.cmp(key) {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return self.read_entry(entry),
            }
        }
        None
    }

    fn read_entry(&self, entry: &IndexEntry) -> Option<String> {
        let block = self.blocks.get(entry.block_id)?;
        let compressed =
            self.data.get(block.offset..block.offset + block.compressed_len)?;
        let raw = zstd::stream::decode_all(compressed).ok()?;
        if raw.len() != block.raw_len {
            return None;
        }
        let end = entry.raw_offset.checked_add(entry.text_len)?;
        let text = raw.get(entry.raw_offset..end)?;
        String::from_utf8(text.to_vec()).ok()
    }
}

pub(super) fn load_cache(
    path: &Path,
    expected_fingerprint: u64,
) -> Option<CacheData> {
    let data = fs::read(path).ok()?;
    parse_cache(data, expected_fingerprint).ok()
}

fn parse_cache(
    data: Vec<u8>,
    expected_fingerprint: u64,
) -> Result<CacheData, String> {
    if data.len() < HEADER_LEN || &data[..8] != CACHE_MAGIC {
        return Err("invalid preview cache header".into());
    }
    let fingerprint = read_u64_at(&data, 8)?;
    if fingerprint != expected_fingerprint {
        return Err("preview cache is stale".into());
    }
    let block_count = read_u32_at(&data, 16)? as usize;
    let entry_count = read_u32_at(&data, 20)? as usize;
    let index_len = usize::try_from(read_u64_at(&data, 24)?)
        .map_err(|_| "preview cache index too large".to_string())?;
    if block_count > MAX_BLOCKS || entry_count > MAX_ENTRIES {
        return Err("preview cache counts out of range".into());
    }
    let table_len = block_count
        .checked_mul(BLOCK_TABLE_ENTRY_LEN)
        .ok_or_else(|| "preview cache table overflow".to_string())?;
    let index_start = HEADER_LEN
        .checked_add(table_len)
        .ok_or_else(|| "preview cache table overflow".to_string())?;
    let index_end = index_start
        .checked_add(index_len)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| "preview cache index out of bounds".to_string())?;

    let blocks = parse_block_table(&data, block_count, index_end)?;
    let entries =
        parse_index(&data[index_start..index_end], entry_count, &blocks)?;
    Ok(CacheData { data, blocks, entries, index_start })
}

fn parse_block_table(
    data: &[u8],
    block_count: usize,
    min_offset: usize,
) -> Result<Vec<BlockMeta>, String> {
    let mut blocks = Vec::with_capacity(block_count);
    for index in 0..block_count {
        let start = HEADER_LEN + index * BLOCK_TABLE_ENTRY_LEN;
        let offset = usize::try_from(read_u64_at(data, start)?)
            .map_err(|_| "preview cache block offset too large".to_string())?;
        let compressed_len = read_u32_at(data, start + 8)? as usize;
        let raw_len = read_u32_at(data, start + 12)? as usize;
        let end = offset
            .checked_add(compressed_len)
            .filter(|&end| offset >= min_offset && end <= data.len())
            .ok_or_else(|| "preview cache block out of bounds".to_string())?;
        if end < offset {
            return Err("preview cache block out of bounds".into());
        }
        blocks.push(BlockMeta { offset, compressed_len, raw_len });
    }
    Ok(blocks)
}

fn parse_index(
    index: &[u8],
    entry_count: usize,
    blocks: &[BlockMeta],
) -> Result<Vec<IndexEntry>, String> {
    let mut entries = Vec::with_capacity(entry_count);
    let mut pos = 0_usize;
    for _ in 0..entry_count {
        let key_len = usize::from(read_u16_at(index, pos)?);
        pos += 2;
        let key_start = pos;
        let key_end = pos
            .checked_add(key_len)
            .filter(|&end| end <= index.len())
            .ok_or_else(|| "preview cache index truncated".to_string())?;
        pos = key_end;
        let block_id = read_u32_at(index, pos)? as usize;
        let raw_offset = read_u32_at(index, pos + 4)? as usize;
        let text_len = read_u32_at(index, pos + 8)? as usize;
        pos += INDEX_ENTRY_FIXED_LEN;
        let block = blocks
            .get(block_id)
            .ok_or_else(|| "preview cache block id out of range".to_string())?;
        let end = raw_offset
            .checked_add(text_len)
            .filter(|&end| end <= block.raw_len)
            .ok_or_else(|| "preview cache text out of bounds".to_string())?;
        if end < raw_offset {
            return Err("preview cache text out of bounds".into());
        }
        entries.push(IndexEntry {
            key_start,
            key_len,
            block_id,
            raw_offset,
            text_len,
        });
    }
    if pos != index.len() {
        return Err("preview cache index has trailing bytes".into());
    }
    Ok(entries)
}

fn read_u16_at(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| "preview cache truncated".to_string())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32_at(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| "preview cache truncated".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_u64_at(data: &[u8], offset: usize) -> Result<u64, String> {
    let bytes = data
        .get(offset..offset + 8)
        .ok_or_else(|| "preview cache truncated".to_string())?;
    Ok(u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6],
        bytes[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_and_lookup() {
        let mut packages = BTreeMap::new();
        packages.insert("one-1_1".into(), "pkgver: one-1_1\n".to_string());
        packages.insert("two-2_1".into(), "pkgver: two-2_1\n".into());
        let bytes = serialize_cache(0x1234, &packages).unwrap();
        let cache = parse_cache(bytes, 0x1234).unwrap();
        assert_eq!(
            cache.lookup("one-1_1").as_deref(),
            Some("pkgver: one-1_1\n")
        );
        assert_eq!(
            cache.lookup("two-2_1").as_deref(),
            Some("pkgver: two-2_1\n")
        );
        assert_eq!(cache.lookup("missing"), None);
    }

    #[test]
    fn cache_rejects_wrong_fingerprint_and_truncation() {
        let mut packages = BTreeMap::new();
        packages.insert("one-1_1".into(), "pkgver: one-1_1\n".into());
        let bytes = serialize_cache(0x1234, &packages).unwrap();
        assert!(parse_cache(bytes.clone(), 0x5678).is_err());
        assert!(
            parse_cache(bytes[..bytes.len() - 1].to_vec(), 0x1234).is_err()
        );
        assert!(parse_cache(Vec::new(), 0x1234).is_err());
    }

    #[test]
    fn cache_splits_large_packages_into_blocks() {
        let mut packages = BTreeMap::new();
        packages.insert("a-1_1".into(), "a".repeat(BLOCK_TARGET_BYTES));
        packages.insert("b-1_1".into(), "b".repeat(BLOCK_TARGET_BYTES));
        let bytes = serialize_cache(7, &packages).unwrap();
        let cache = parse_cache(bytes, 7).unwrap();
        assert_eq!(cache.blocks.len(), 2);
        assert_eq!(
            cache.lookup("a-1_1").as_deref(),
            Some("a".repeat(BLOCK_TARGET_BYTES).as_str())
        );
        assert_eq!(
            cache.lookup("b-1_1").as_deref(),
            Some("b".repeat(BLOCK_TARGET_BYTES).as_str())
        );
    }
}
