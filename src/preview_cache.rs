use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    env,
    ffi::OsString,
    fmt::Write as _,
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    process,
    time::UNIX_EPOCH,
};

use crate::plist::{self, Value};

const CACHE_MAGIC: &[u8; 8] = b"NILPRV01";
const CACHE_FILE_NAME: &str = "preview-v1.cache";
const HEADER_LEN: usize = 32;
const BLOCK_TABLE_ENTRY_LEN: usize = 16;
const INDEX_ENTRY_FIXED_LEN: usize = 12;
const BLOCK_TARGET_BYTES: usize = 64 * 1024;
const COMPRESSION_LEVEL: i32 = 3;
const MAX_BLOCKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 5_000_000;
const CONFIG_DIRS: [&str; 2] = ["/etc/xbps.d", "/usr/share/xbps.d"];
const DEFAULT_ROOTDIR: &str = "/";
const DEFAULT_METADIR: &str = "var/db/xbps";
const CACHE_SUBDIR: &str = "nil";

pub fn lookup(package: &str, verbose: bool) -> Option<String> {
    let state = cache_state()?;
    if let Some(cache) = load_cache(&state.path, state.fingerprint) {
        return cache.lookup(package);
    }
    if let Err(err) = build_cache(&state, verbose) {
        warn(verbose, &format!("preview cache build failed: {err}"));
        return None;
    }
    let cache = load_cache(&state.path, state.fingerprint)?;
    cache.lookup(package)
}

pub fn prewarm(verbose: bool) {
    let Some(state) = cache_state() else {
        return;
    };
    if cache_is_current(&state.path, state.fingerprint) {
        return;
    }
    match build_cache(&state, verbose) {
        Ok(()) => {
            if verbose {
                eprintln!("[nil] built preview cache");
            }
        }
        Err(err) => {
            warn(verbose, &format!("preview cache build failed: {err}"));
        }
    }
}

fn cache_is_current(path: &Path, expected_fingerprint: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0_u8; HEADER_LEN];
    if file.read_exact(&mut header).is_err() || &header[..8] != CACHE_MAGIC {
        return false;
    }
    read_u64_at(&header, 8).ok() == Some(expected_fingerprint)
}

fn warn(verbose: bool, message: &str) {
    if verbose {
        eprintln!("[nil] warning: {message}");
    }
}

struct CacheState {
    path: PathBuf,
    fingerprint: u64,
    repos: Vec<RepoSource>,
}

struct RepoSource {
    uri: String,
    repodata: PathBuf,
}

fn cache_state() -> Option<CacheState> {
    let config = load_repo_config();
    let arch = target_architecture(config.architecture.as_deref())?;
    let repos = resolve_repos(&config, &arch);
    if repos.is_empty() {
        return None;
    }
    let path = cache_path();
    let fingerprint = fingerprint(&arch, &repos);
    Some(CacheState { path, fingerprint, repos })
}

fn cache_path() -> PathBuf {
    if let Some(dir) = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
    {
        return dir.join(CACHE_SUBDIR).join(CACHE_FILE_NAME);
    }
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        let home = PathBuf::from(home);
        return home.join(".cache").join(CACHE_SUBDIR).join(CACHE_FILE_NAME);
    }
    let uid = unsafe { libc::geteuid() };
    env::temp_dir().join(format!("nil-cache-{uid}")).join(CACHE_FILE_NAME)
}

fn resolve_repos(config: &RepoConfig, arch: &str) -> Vec<RepoSource> {
    let metadir = config.rootdir.join(DEFAULT_METADIR);
    config
        .repositories
        .iter()
        .map(|uri| {
            let repodata = if uri.contains("://") {
                metadir
                    .join(remote_repo_string(uri))
                    .join(format!("{arch}-repodata"))
            } else {
                PathBuf::from(uri).join(format!("{arch}-repodata"))
            };
            RepoSource { uri: uri.clone(), repodata }
        })
        .collect()
}

fn remote_repo_string(uri: &str) -> String {
    uri.chars()
        .map(|c| if matches!(c, '.' | ':' | '/') { '_' } else { c })
        .collect()
}

struct Fingerprint(u64);

impl Fingerprint {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }
}

fn fingerprint(arch: &str, repos: &[RepoSource]) -> u64 {
    let mut hasher = Fingerprint::new();
    hasher.write(arch.as_bytes());
    for repo in repos {
        hasher.write(repo.uri.as_bytes());
        hasher.write(repo.repodata.to_string_lossy().as_bytes());
        match fs::metadata(&repo.repodata) {
            Ok(meta) => {
                hasher.write(&[1]);
                hasher.write_u64(meta.len());
                if let Ok(modified) = meta.modified()
                    && let Ok(duration) = modified.duration_since(UNIX_EPOCH)
                {
                    hasher.write_u64(duration.as_secs());
                    hasher.write(&duration.subsec_nanos().to_le_bytes());
                }
            }
            Err(_) => hasher.write(&[0]),
        }
    }
    hasher.0
}

fn target_architecture(config_arch: Option<&str>) -> Option<String> {
    if let Some(arch) = env_value("XBPS_TARGET_ARCH") {
        return Some(arch);
    }
    if let Some(arch) = env_value("XBPS_ARCH") {
        return Some(arch);
    }
    if let Some(arch) = config_arch.filter(|arch| !arch.is_empty()) {
        return Some(arch.to_string());
    }
    uname_machine()
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn uname_machine() -> Option<String> {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    if unsafe { libc::uname(uts.as_mut_ptr()) } != 0 {
        return None;
    }
    let uts = unsafe { uts.assume_init() };
    let machine = unsafe { std::ffi::CStr::from_ptr(uts.machine.as_ptr()) };
    machine.to_str().ok().map(ToOwned::to_owned)
}

#[derive(Debug)]
struct RepoConfig {
    rootdir: PathBuf,
    architecture: Option<String>,
    repositories: Vec<String>,
}

struct ConfigFile {
    basename: OsString,
    content: String,
}

fn load_repo_config() -> RepoConfig {
    let files = CONFIG_DIRS
        .into_iter()
        .map(Path::new)
        .flat_map(read_config_dir)
        .collect::<Vec<_>>();
    parse_repo_config(&files)
}

fn read_config_dir(dir: &Path) -> Vec<ConfigFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".conf"))
        .collect::<Vec<_>>();
    paths.sort_by_key(std::fs::DirEntry::file_name);
    paths
        .into_iter()
        .filter_map(|entry| {
            let content = fs::read_to_string(entry.path()).ok()?;
            Some(ConfigFile { basename: entry.file_name(), content })
        })
        .collect()
}

fn parse_repo_config(files: &[ConfigFile]) -> RepoConfig {
    let mut config = RepoConfig {
        rootdir: PathBuf::from(DEFAULT_ROOTDIR),
        architecture: None,
        repositories: Vec::new(),
    };
    let mut seen = HashSet::new();
    let mut seen_repos = HashSet::new();
    for file in files {
        if !seen.insert(file.basename.clone()) {
            continue;
        }
        for line in file.content.lines() {
            let Some((key, value)) = parse_config_line(line) else {
                continue;
            };
            match key {
                "rootdir" if !value.is_empty() => {
                    config.rootdir = PathBuf::from(value);
                }
                "architecture" if !value.is_empty() => {
                    config.architecture = Some(value.to_string());
                }
                "repository"
                    if !value.is_empty()
                        && seen_repos.insert(value.to_string()) =>
                {
                    config.repositories.push(value.to_string());
                }
                _ => {}
            }
        }
    }
    config
}

fn parse_config_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

fn build_cache(state: &CacheState, verbose: bool) -> Result<(), String> {
    ensure_cache_parent(&state.path)?;
    let mut packages = BTreeMap::new();
    for repo in &state.repos {
        if !repo.repodata.is_file() {
            continue;
        }
        let repo_packages = match read_repo_packages(repo) {
            Ok(repo_packages) => repo_packages,
            Err(err) => {
                warn(
                    verbose,
                    &format!(
                        "skipping preview cache repo {}: {err}",
                        repo.repodata.display()
                    ),
                );
                continue;
            }
        };
        for (pkgver, rendered) in repo_packages {
            packages.entry(pkgver).or_insert(rendered);
        }
    }
    if packages.is_empty() {
        return Err("no remote packages available".into());
    }
    let bytes = serialize_cache(state.fingerprint, &packages)?;
    write_cache_file(&state.path, &bytes)
}

fn read_repo_packages(
    repo: &RepoSource,
) -> Result<BTreeMap<String, String>, String> {
    let mut packages = BTreeMap::new();
    let index = read_index_plist(&repo.repodata)?;
    plist::parse_index_packages(&index, |pkgname, fields| {
        if let Some((pkgver, rendered)) =
            render_package(pkgname, &repo.uri, fields)
        {
            packages.entry(pkgver).or_insert(rendered);
        }
    })?;
    Ok(packages)
}

fn ensure_cache_parent(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "preview cache path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|err| {
        format!("failed to create cache directory {}: {err}", parent.display())
    })?;
    Ok(())
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp =
        path.with_file_name(format!("{CACHE_FILE_NAME}.tmp-{}", process::id()));
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to write preview cache {}: {err}",
            tmp.display()
        ));
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to replace preview cache {}: {err}",
            path.display()
        ));
    }
    Ok(())
}

fn render_package(
    pkgname: &str,
    repository: &str,
    fields: &[(String, Value)],
) -> Option<(String, String)> {
    let pkgver = fields.iter().find_map(|(key, value)| {
        if key != "pkgver" {
            return None;
        }
        match value {
            Value::String(text) => Some(text.clone()),
            _ => None,
        }
    })?;
    let mut rows = fields
        .iter()
        .map(|(key, value)| (key.as_str(), RenderValue::Borrowed(value)))
        .collect::<Vec<_>>();
    if !fields.iter().any(|(key, _)| key == "pkgname") {
        rows.push(("pkgname", RenderValue::Text(pkgname)));
    }
    if !fields.iter().any(|(key, _)| key == "repository") {
        rows.push(("repository", RenderValue::Text(repository)));
    }
    rows.sort_by(|left, right| left.0.cmp(right.0));
    let mut rendered = String::new();
    for (key, value) in rows {
        render_field(&mut rendered, key, value, "");
    }
    Some((pkgver, rendered))
}

#[derive(Clone, Copy)]
enum RenderValue<'a> {
    Borrowed(&'a Value),
    Text(&'a str),
}

fn render_field(
    out: &mut String,
    key: &str,
    value: RenderValue<'_>,
    indent: &str,
) {
    match value {
        RenderValue::Text(text) => {
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::String(text)) => {
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::Integer(number)) => {
            let _ =
                writeln!(out, "{indent}{key}: {}", humanize_number(*number));
        }
        RenderValue::Borrowed(Value::Bool(value)) => {
            let text = if *value { "yes" } else { "no" };
            let _ = writeln!(out, "{indent}{key}: {text}");
        }
        RenderValue::Borrowed(Value::Data(size)) => {
            let size = i64::try_from(*size).unwrap_or(i64::MAX);
            let _ = writeln!(out, "{indent}{key}: {}", humanize_number(size));
        }
        RenderValue::Borrowed(Value::Array(items)) => {
            let _ = writeln!(out, "{indent}{key}:");
            for item in items {
                match item {
                    Value::String(text) => {
                        let _ = writeln!(out, "{indent}\t{text}");
                    }
                    other => {
                        render_field(
                            out,
                            key,
                            RenderValue::Borrowed(other),
                            "  ",
                        );
                    }
                }
            }
        }
        RenderValue::Borrowed(Value::Dict(entries)) => {
            let _ = writeln!(out, "{indent}{key}:");
            let mut sorted = entries.iter().collect::<Vec<_>>();
            sorted.sort_by(|left, right| left.0.cmp(&right.0));
            for (child_key, child_value) in sorted {
                render_field(
                    out,
                    child_key,
                    RenderValue::Borrowed(child_value),
                    "  ",
                );
            }
        }
    }
}

pub(crate) fn humanize_number(number: i64) -> String {
    if number < 0 {
        return format!("{number}B");
    }
    let prefixes = ["", "K", "M", "G", "T", "P", "E"];
    let suffix = "B";
    let base_len = 2 + suffix.len();
    let max_scale = 7;
    let mut bytes = i128::from(number) * 100;
    let mut max = 100_i128;
    for _ in 0..(7 - base_len) {
        max *= 10;
    }
    let mut scale = 0_usize;
    while bytes >= max - 50 && scale < max_scale {
        bytes /= 1024;
        scale += 1;
    }
    let prefix = prefixes.get(scale).copied().unwrap_or("");
    if bytes < 995 && scale > 0 {
        let rounded = (bytes + 5) / 10;
        format!("{}.{}{prefix}{suffix}", rounded / 10, rounded % 10)
    } else {
        format!("{}{prefix}{suffix}", (bytes + 50) / 100)
    }
}

fn read_index_plist(path: &Path) -> Result<String, String> {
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
        let size = usize::try_from(size)
            .map_err(|_| "index.plist is too large".to_string())?;
        let mut content = vec![0_u8; size];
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
                .checked_shl(8)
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

fn serialize_cache(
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

struct CacheData {
    data: Vec<u8>,
    blocks: Vec<BlockMeta>,
    entries: Vec<IndexEntry>,
    index_start: usize,
}

impl CacheData {
    fn lookup(&self, package: &str) -> Option<String> {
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

fn load_cache(path: &Path, expected_fingerprint: u64) -> Option<CacheData> {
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

    fn field(key: &str, value: Value) -> (String, Value) {
        (key.to_string(), value)
    }

    #[test]
    fn humanizes_sizes_like_xbps_query() {
        assert_eq!(humanize_number(9469), "9469B");
        assert_eq!(humanize_number(36429), "36KB");
        assert_eq!(humanize_number(1_232_079), "1203KB");
        assert_eq!(humanize_number(23_516_257), "22MB");
        assert_eq!(humanize_number(123_165_079), "117MB");
        assert_eq!(humanize_number(10_000), "9.8KB");
    }

    #[test]
    fn renders_package_fields_sorted_and_nested() {
        let fields = vec![
            field("short_desc", Value::String("Steam locomotive".into())),
            field("pkgver", Value::String("sl-5.05_1".into())),
            field("filename-size", Value::Integer(9469)),
            field(
                "run_depends",
                Value::Array(vec![Value::String("glibc>=2.36_1".into())]),
            ),
            field(
                "alternatives",
                Value::Dict(vec![field(
                    "7z",
                    Value::Array(vec![Value::String(
                        "7z:/usr/bin/7zip".into(),
                    )]),
                )]),
            ),
            field("preserve", Value::Bool(true)),
            field("install-msg", Value::Data(18)),
        ];
        let (pkgver, rendered) =
            render_package("sl", "https://example.org/repo", &fields).unwrap();
        assert_eq!(pkgver, "sl-5.05_1");
        let expected = "\
alternatives:
  7z:
  \t7z:/usr/bin/7zip
filename-size: 9469B
install-msg: 18B
pkgname: sl
pkgver: sl-5.05_1
preserve: yes
repository: https://example.org/repo
run_depends:
\tglibc>=2.36_1
short_desc: Steam locomotive
";
        assert_eq!(rendered, expected);
    }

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
    fn parses_repo_config_precedence() {
        let files = vec![
            ConfigFile {
                basename: "00.conf".into(),
                content: "repository=https://a.example/repo\nrootdir=/mnt\n"
                    .into(),
            },
            ConfigFile {
                basename: "00.conf".into(),
                content: "repository=https://ignored.example/\n".into(),
            },
            ConfigFile {
                basename: "10.conf".into(),
                content:
                    "architecture=aarch64\nrepository=https://a.example/repo\n"
                        .into(),
            },
        ];
        let config = parse_repo_config(&files);
        assert_eq!(config.rootdir, PathBuf::from("/mnt"));
        assert_eq!(config.architecture.as_deref(), Some("aarch64"));
        assert_eq!(config.repositories, vec!["https://a.example/repo"]);
        assert_eq!(
            remote_repo_string("https://a.example:8080/repo/x86_64"),
            "https___a_example_8080_repo_x86_64"
        );
    }
}
