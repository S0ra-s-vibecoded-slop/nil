use std::{
    fs::File,
    io::{self, BufReader, Read},
    path::Path,
};

/// index.plist is a few megabytes at most. A header claiming more is corrupt
/// or hostile, and allocating it would panic on capacity overflow before
/// `read_exact` could report the short read.
const MAX_INDEX_BYTES: u64 = 256 * 1024 * 1024;

pub(super) fn read_index_plist(path: &Path) -> Result<String, String> {
    let file = File::open(path)
        .map_err(|err| format!("failed to open {}: {err}", path.display()))?;
    let decoder = zstd::stream::Decoder::new(BufReader::new(file))
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    index_plist_from_reader(decoder)
}

fn index_plist_from_reader<R: Read>(mut reader: R) -> Result<String, String> {
    loop {
        let Some(header) = read_tar_header(&mut reader)? else {
            return Err("index.plist not found in repodata".into());
        };
        let name = tar_field(&header[0..100]);
        let size = tar_size(&header[124..136])?;
        let kind = tar_type(header[156]);
        if kind == b'x' || kind == b'L' {
            skip_tar_data(&mut reader, size)?;
            continue;
        }
        if name != "index.plist" {
            skip_tar_data(&mut reader, size)?;
            continue;
        }
        if size > MAX_INDEX_BYTES {
            return Err(format!("index.plist is too large: {size} bytes"));
        }
        let size = usize::try_from(size)
            .map_err(|_| "index.plist is too large".to_string())?;
        let mut content = Vec::new();
        content
            .try_reserve_exact(size)
            .map_err(|err| format!("failed to allocate index.plist: {err}"))?;
        content.resize(size, 0);
        reader
            .read_exact(&mut content)
            .map_err(|err| format!("failed to read index.plist: {err}"))?;
        return String::from_utf8(content)
            .map_err(|err| format!("index.plist is not UTF-8: {err}"));
    }
}

fn read_tar_header<R: Read>(
    reader: &mut R,
) -> Result<Option<[u8; 512]>, String> {
    let mut header = [0_u8; 512];
    let mut filled = 0;
    while filled < header.len() {
        let read = reader
            .read(&mut header[filled..])
            .map_err(|err| format!("failed to read repodata archive: {err}"))?;
        if read == 0 {
            if filled == 0 {
                return Ok(None);
            }
            return Err("truncated tar header".into());
        }
        filled += read;
    }
    if header.iter().all(|&byte| byte == 0) {
        return Ok(None);
    }
    Ok(Some(header))
}

fn tar_field(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

fn tar_size(bytes: &[u8]) -> Result<u64, String> {
    let text = tar_field(bytes);
    if text.is_empty() {
        return Ok(0);
    }
    if let Some(first) = bytes.first()
        && first & 0x80 != 0
    {
        let mut value = u64::from(first & 0x7f);
        for &byte in &bytes[1..] {
            value = value
                .checked_mul(256)
                .and_then(|value| value.checked_add(u64::from(byte)))
                .ok_or_else(|| "tar size overflow".to_string())?;
        }
        return Ok(value);
    }
    u64::from_str_radix(&text, 8)
        .map_err(|_| format!("invalid tar size: {text}"))
}

fn tar_type(byte: u8) -> u8 {
    if byte == 0 { b'0' } else { byte }
}

fn skip_tar_data<R: Read>(reader: &mut R, size: u64) -> Result<(), String> {
    let padding = (512 - (size % 512)) % 512;
    let total = size
        .checked_add(padding)
        .ok_or_else(|| "tar entry size overflow".to_string())?;
    let copied = io::copy(&mut reader.take(total), &mut io::sink())
        .map_err(|err| format!("failed to skip tar data: {err}"))?;
    if copied != total {
        return Err("truncated tar entry".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_index_plist_from_zstd_tar() {
        let content = b"<plist><dict/></plist>";
        let mut header = [0_u8; 512];
        header[..11].copy_from_slice(b"index.plist");
        let size = format!("{:011o}\0", content.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        let mut tar = Vec::new();
        tar.extend_from_slice(&header);
        tar.extend_from_slice(content);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
        let compressed = zstd::stream::encode_all(tar.as_slice(), 1).unwrap();
        let stream =
            zstd::stream::Decoder::new(io::Cursor::new(compressed)).unwrap();
        let plist = index_plist_from_reader(stream).unwrap();
        assert_eq!(plist, String::from_utf8_lossy(content));
    }

    #[test]
    fn rejects_an_oversized_index_before_allocating() {
        let mut header = [0_u8; 512];
        header[..11].copy_from_slice(b"index.plist");
        // Base-256 size past the limit and past Vec's capacity.
        let size: u64 = MAX_INDEX_BYTES + 1;
        header[124] = 0x80;
        header[128..136].copy_from_slice(&size.to_be_bytes());
        header[156] = b'0';
        let compressed = zstd::stream::encode_all(&header[..], 1).unwrap();
        let stream =
            zstd::stream::Decoder::new(io::Cursor::new(compressed)).unwrap();
        let err = index_plist_from_reader(stream).unwrap_err();
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn rejects_a_base256_size_that_overflows() {
        let mut header = [0_u8; 512];
        header[..11].copy_from_slice(b"index.plist");
        header[124] = 0xff;
        header[156] = b'0';
        let err = tar_size(&header[124..136]).unwrap_err();
        assert_eq!(err, "tar size overflow");
    }
}
