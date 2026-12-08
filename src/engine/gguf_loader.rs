//! Zero-copy GGUF v2/v3 memory-mapped tensor loader and embedded SentencePiece
//! / GPT-2 byte-level BPE tokenizer for pure-Rust in-process neural inference
//! (`EngineKind::InProcessRust`).
//!
//! Uses `libc::mmap` (`PROT_READ | MAP_PRIVATE`) on Unix hosts and Win32
//! `CreateFileMappingW`/`MapViewOfFile` (`PAGE_READONLY` / `FILE_MAP_READ`) on
//! Windows hosts so gigabyte-scale GGUF weights map with zero heap duplication
//! and zero new Cargo dependencies, with a safe heap-read fallback on other
//! platforms and an in-memory constructor ([`GgufModelFile::from_bytes`]) for
//! hermetic tests.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::fs::File;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};

use super::gguf_preflight::{GgmlType, GGUF_MAGIC};

/// Default GGUF tensor data alignment in bytes when `general.alignment` is absent.
pub const DEFAULT_GGUF_ALIGNMENT: u64 = 32;

/// Token type IDs defined by `llama.cpp` / GGUF `tokenizer.ggml.token_type`.
pub const TOKEN_TYPE_NORMAL: i32 = 1;
pub const TOKEN_TYPE_UNKNOWN: i32 = 2;
pub const TOKEN_TYPE_CONTROL: i32 = 3;
pub const TOKEN_TYPE_USER_DEFINED: i32 = 4;
pub const TOKEN_TYPE_UNUSED: i32 = 5;
pub const TOKEN_TYPE_BYTE: i32 = 6;

const MAX_KV_COUNT: u64 = 65_536;
const MAX_TENSOR_COUNT: u64 = 65_536;
const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARRAY_LEN: usize = 2_097_152;
const MAX_ARRAY_NESTING_DEPTH: usize = 4;
const SPIECE_UNDERLINE: char = '\u{2581}';

// ============================================================================
// Zero-copy read-only backing (Unix mmap + cross-platform Vec<u8> fallback)
// ============================================================================

#[cfg(unix)]
struct UnixMmap {
    ptr: *mut libc::c_void,
    len: usize,
}

#[cfg(unix)]
// SAFETY: `UnixMmap` holds an immutable `PROT_READ | MAP_PRIVATE` mapping whose
// lifetime is strictly bound to `self` and unmapped only in `Drop`.
unsafe impl Send for UnixMmap {}
#[cfg(unix)]
// SAFETY: Shared immutable byte access (`&[u8]`) across threads is safe.
unsafe impl Sync for UnixMmap {}

#[cfg(unix)]
impl UnixMmap {
    fn map_file(file: &File, len: usize) -> Result<Self> {
        use std::os::unix::io::AsRawFd;
        ensure!(len > 0, "cannot mmap zero-length file");
        ensure!(
            len <= isize::MAX as usize,
            "file length {len} exceeds addressable slice size"
        );
        // SAFETY: `file` is a valid open descriptor, `len > 0`, read-only private mapping.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error()).context("mmap failed for GGUF file");
        }
        Ok(Self { ptr, len })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        // SAFETY: `self.ptr` is a valid read-only mapping of `self.len` bytes
        // created by `libc::mmap` and alive for `&self`.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }
}

#[cfg(unix)]
impl Drop for UnixMmap {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            // SAFETY: `self.ptr` and `self.len` came directly from `libc::mmap`.
            unsafe {
                let _ = libc::munmap(self.ptr, self.len);
            }
        }
    }
}

#[cfg(windows)]
mod win_mmap {
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;

    use anyhow::{ensure, Context, Result};

    const PAGE_READONLY: u32 = 0x02;
    const FILE_MAP_READ: u32 = 0x0004;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(
            file_handle: *mut c_void,
            file_mapping_attributes: *const c_void,
            protect: u32,
            max_size_high: u32,
            max_size_low: u32,
            name: *const u16,
        ) -> *mut c_void;

        fn MapViewOfFile(
            file_mapping_object: *mut c_void,
            desired_access: u32,
            file_offset_high: u32,
            file_offset_low: u32,
            number_of_bytes_to_map: usize,
        ) -> *mut c_void;

        fn UnmapViewOfFile(base_address: *const c_void) -> i32;
        fn CloseHandle(object: *mut c_void) -> i32;
    }

    pub(super) struct WindowsMmap {
        ptr: *mut c_void,
        len: usize,
    }

    // SAFETY: `WindowsMmap` holds an immutable `FILE_MAP_READ` view whose
    // lifetime is strictly bound to `self` and unmapped only in `Drop`.
    unsafe impl Send for WindowsMmap {}
    // SAFETY: Shared immutable byte access (`&[u8]`) across threads is safe.
    unsafe impl Sync for WindowsMmap {}

    impl WindowsMmap {
        pub(super) fn map_file(file: &File, len: usize) -> Result<Self> {
            ensure!(len > 0, "cannot mmap zero-length file");
            ensure!(
                len <= isize::MAX as usize,
                "file length {len} exceeds addressable slice size"
            );
            // SAFETY: `file` is a valid open Windows file handle and `len > 0`.
            // Passing 0/0 maps the entire current file size read-only.
            let mapping = unsafe {
                CreateFileMappingW(
                    file.as_raw_handle(),
                    std::ptr::null(),
                    PAGE_READONLY,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            if mapping.is_null() {
                return Err(std::io::Error::last_os_error())
                    .context("CreateFileMappingW failed for GGUF file");
            }
            // SAFETY: `mapping` is a valid non-null read-only file mapping handle
            // and `len` matches the file metadata size.
            let ptr = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len) };
            let map_err = if ptr.is_null() {
                Some(std::io::Error::last_os_error())
            } else {
                None
            };
            // SAFETY: Win32 guarantees closing the mapping handle does not unmap
            // an active view; the kernel retains its reference until `UnmapViewOfFile`.
            unsafe {
                let _ = CloseHandle(mapping);
            }
            if let Some(err) = map_err {
                return Err(err).context("MapViewOfFile failed for GGUF file");
            }
            Ok(Self { ptr, len })
        }

        #[inline]
        pub(super) fn as_slice(&self) -> &[u8] {
            // SAFETY: `self.ptr` is a valid read-only view of `self.len` bytes
            // created by `MapViewOfFile` and alive for `&self`.
            unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
        }
    }

    impl Drop for WindowsMmap {
        fn drop(&mut self) {
            if !self.ptr.is_null() && self.len > 0 {
                // SAFETY: `self.ptr` came directly from `MapViewOfFile`.
                unsafe {
                    let _ = UnmapViewOfFile(self.ptr);
                }
            }
        }
    }
}

enum MmapBacking {
    #[cfg(unix)]
    Mmap(UnixMmap),
    #[cfg(windows)]
    Mmap(win_mmap::WindowsMmap),
    Heap(Vec<u8>),
}

impl MmapBacking {
    fn open_file(path: &Path) -> Result<Self> {
        let file =
            File::open(path).with_context(|| format!("opening GGUF file {}", path.display()))?;
        let meta = file
            .metadata()
            .with_context(|| format!("stat GGUF file {}", path.display()))?;
        let len = usize::try_from(meta.len()).with_context(|| {
            format!(
                "GGUF file {} exceeds platform address space",
                path.display()
            )
        })?;
        if len == 0 {
            return Ok(Self::Heap(Vec::new()));
        }
        #[cfg(unix)]
        {
            match UnixMmap::map_file(&file, len) {
                Ok(m) => Ok(Self::Mmap(m)),
                Err(_) => {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("reading GGUF file {}", path.display()))?;
                    Ok(Self::Heap(bytes))
                }
            }
        }
        #[cfg(windows)]
        {
            match win_mmap::WindowsMmap::map_file(&file, len) {
                Ok(m) => Ok(Self::Mmap(m)),
                Err(_) => {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("reading GGUF file {}", path.display()))?;
                    Ok(Self::Heap(bytes))
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = file;
            let bytes = std::fs::read(path)
                .with_context(|| format!("reading GGUF file {}", path.display()))?;
            Ok(Self::Heap(bytes))
        }
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            #[cfg(any(unix, windows))]
            Self::Mmap(m) => m.as_slice(),
            Self::Heap(v) => v.as_slice(),
        }
    }

    #[inline]
    fn is_mmap(&self) -> bool {
        #[cfg(any(unix, windows))]
        {
            matches!(self, Self::Mmap(_))
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }
}

// ============================================================================
// GGUF Metadata Values & Tensor Descriptors
// ============================================================================

/// Typed GGUF metadata array storage (compact typed vectors avoid enum bloat
/// across 262k-token vocabularies).
#[derive(Debug, Clone)]
pub enum GgufArray {
    U8(Vec<u8>),
    I8(Vec<i8>),
    U16(Vec<u16>),
    I16(Vec<i16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    Bool(Vec<bool>),
    String(Vec<String>),
    U64(Vec<u64>),
    I64(Vec<i64>),
    F64(Vec<f64>),
    Nested(Vec<GgufArray>),
}

/// Typed GGUF metadata KV value.
#[derive(Debug, Clone)]
pub enum GgufValue {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    Bool(bool),
    String(String),
    U64(u64),
    I64(i64),
    F64(f64),
    Array(GgufArray),
}

impl GgufValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::U8(v) => Some(u64::from(v)),
            Self::I8(v) => u64::try_from(v).ok(),
            Self::U16(v) => Some(u64::from(v)),
            Self::I16(v) => u64::try_from(v).ok(),
            Self::U32(v) => Some(u64::from(v)),
            Self::I32(v) => u64::try_from(v).ok(),
            Self::U64(v) => Some(v),
            Self::I64(v) => u64::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        self.as_u64().and_then(|v| u32::try_from(v).ok())
    }

    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Self::F32(v) => Some(v),
            Self::F64(v) => Some(v as f32),
            Self::U32(v) => Some(v as f32),
            Self::I32(v) => Some(v as f32),
            Self::U64(v) => Some(v as f32),
            Self::I64(v) => Some(v as f32),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }
}

/// Descriptor for a single tensor inside a GGUF file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GgufTensorInfo {
    pub name: String,
    /// GGML dimension order: `dims[0]` is innermost contiguous row width (`ne[0]`),
    /// `dims[1]` is number of rows (`ne[1]`), etc.
    pub dims: Vec<u64>,
    pub qtype: GgmlType,
    /// Byte offset relative to `GgufModelFile::data_offset()`.
    pub offset: u64,
    /// Exact payload byte length computed from `dims` and `qtype`.
    pub byte_size: u64,
}

/// Zero-copy memory-mapped GGUF v2/v3 model container.
pub struct GgufModelFile {
    backing: MmapBacking,
    version: u32,
    alignment: u64,
    data_offset: usize,
    metadata: BTreeMap<String, GgufValue>,
    tensors: HashMap<String, GgufTensorInfo>,
    tensor_names: Vec<String>,
}

impl GgufModelFile {
    /// Open and memory-map a GGUF v2/v3 file from disk, parsing its KV metadata
    /// and validating every tensor slice against the mapped byte length.
    pub fn open(path: &Path) -> Result<Self> {
        let backing = MmapBacking::open_file(path)?;
        Self::parse_backing(backing)
            .with_context(|| format!("loading GGUF model {}", path.display()))
    }

    /// Parse a GGUF v2/v3 payload directly from an owned byte vector (useful
    /// for synthetic in-memory tests).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::parse_backing(MmapBacking::Heap(bytes))
    }

    fn parse_backing(backing: MmapBacking) -> Result<Self> {
        let (version, alignment, data_offset, metadata, tensors, tensor_names) = {
            let bytes = backing.as_slice();
            let mut cur = SliceCursor::new(bytes);

            let magic = cur.read_bytes(4).context("reading GGUF magic")?;
            if magic != GGUF_MAGIC {
                bail!(
                    "invalid GGUF magic: expected {:?}, got {:?}",
                    GGUF_MAGIC,
                    magic
                );
            }
            let version = cur.read_u32()?;
            if !(2..=3).contains(&version) {
                bail!("unsupported GGUF version {version} (expected v2 or v3)");
            }
            let tensor_count = cur.read_u64()?;
            let kv_count = cur.read_u64()?;
            ensure!(
                tensor_count <= MAX_TENSOR_COUNT,
                "GGUF tensor count {tensor_count} exceeds safety cap {MAX_TENSOR_COUNT}"
            );
            ensure!(
                kv_count <= MAX_KV_COUNT,
                "GGUF KV count {kv_count} exceeds safety cap {MAX_KV_COUNT}"
            );

            let mut metadata = BTreeMap::new();
            for _ in 0..kv_count {
                let key = cur.read_string()?;
                let val_type = cur.read_u32()?;
                let val = cur.read_value(val_type, 0)?;
                metadata.insert(key, val);
            }

            let alignment = metadata
                .get("general.alignment")
                .and_then(GgufValue::as_u64)
                .unwrap_or(DEFAULT_GGUF_ALIGNMENT);
            ensure!(
                alignment > 0 && alignment.is_power_of_two(),
                "invalid GGUF general.alignment {alignment} (must be a non-zero power of two)"
            );

            let mut tensors = HashMap::with_capacity(tensor_count as usize);
            let mut tensor_names = Vec::with_capacity(tensor_count as usize);

            for _ in 0..tensor_count {
                let name = cur.read_string()?;
                let n_dims = cur.read_u32()?;
                ensure!(
                    n_dims <= 8,
                    "tensor `{name}` has unsupported rank {n_dims} (> 8)"
                );
                let mut dims = Vec::with_capacity(n_dims as usize);
                let mut elements = if n_dims == 0 { 0u64 } else { 1u64 };
                for _ in 0..n_dims {
                    let d = cur.read_u64()?;
                    dims.push(d);
                    elements = elements
                        .checked_mul(d)
                        .ok_or_else(|| anyhow::anyhow!("tensor `{name}` element count overflow"))?;
                }
                let qtype_id = cur.read_u32()?;
                let qtype = GgmlType::from_id(qtype_id);
                let byte_size = qtype.tensor_bytes(elements).ok_or_else(|| {
                    anyhow::anyhow!(
                        "unsupported or unknown GGUF tensor type id {qtype_id} on `{name}`"
                    )
                })?;
                let offset = cur.read_u64()?;

                tensor_names.push(name.clone());
                let prev = tensors.insert(
                    name.clone(),
                    GgufTensorInfo {
                        name,
                        dims,
                        qtype,
                        offset,
                        byte_size,
                    },
                );
                ensure!(prev.is_none(), "duplicate tensor name in GGUF header");
            }

            let header_end = cur.pos() as u64;
            let data_offset_u64 = align_up(header_end, alignment)
                .ok_or_else(|| anyhow::anyhow!("GGUF data_offset alignment overflow"))?;
            let data_offset = usize::try_from(data_offset_u64)
                .context("GGUF data_offset exceeds platform usize")?;

            // Validate every tensor slice fits within the mapped file before returning.
            for info in tensors.values() {
                let rel_off = usize::try_from(info.offset).with_context(|| {
                    format!(
                        "tensor `{}` offset {} overflows usize",
                        info.name, info.offset
                    )
                })?;
                let len = usize::try_from(info.byte_size).with_context(|| {
                    format!(
                        "tensor `{}` byte_size {} overflows usize",
                        info.name, info.byte_size
                    )
                })?;
                let start = data_offset.checked_add(rel_off).ok_or_else(|| {
                    anyhow::anyhow!("tensor `{}` start offset overflow", info.name)
                })?;
                let end = start
                    .checked_add(len)
                    .ok_or_else(|| anyhow::anyhow!("tensor `{}` end offset overflow", info.name))?;
                ensure!(
                    end <= bytes.len(),
                    "tensor `{}` slice [{}..{}] exceeds mapped GGUF file length {}",
                    info.name,
                    start,
                    end,
                    bytes.len()
                );
            }

            (
                version,
                alignment,
                data_offset,
                metadata,
                tensors,
                tensor_names,
            )
        };

        Ok(Self {
            backing,
            version,
            alignment,
            data_offset,
            metadata,
            tensors,
            tensor_names,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn alignment(&self) -> u64 {
        self.alignment
    }

    pub fn data_offset(&self) -> usize {
        self.data_offset
    }

    pub fn file_len(&self) -> usize {
        self.backing.as_slice().len()
    }

    pub fn is_mmap(&self) -> bool {
        self.backing.is_mmap()
    }

    pub fn metadata(&self) -> &BTreeMap<String, GgufValue> {
        &self.metadata
    }

    pub fn tensor_names(&self) -> &[String] {
        &self.tensor_names
    }

    pub fn tensor_count(&self) -> usize {
        self.tensors.len()
    }

    pub fn has_tensor(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }

    pub fn tensor_info(&self, name: &str) -> Option<&GgufTensorInfo> {
        self.tensors.get(name)
    }

    /// Return the full read-only mapped byte slice of the GGUF file.
    #[inline]
    pub fn raw_bytes(&self) -> &[u8] {
        self.backing.as_slice()
    }

    /// Return the tensor descriptor and validated byte range inside
    /// [`Self::raw_bytes`] for `name`.
    pub fn tensor_range(&self, name: &str) -> Result<(&GgufTensorInfo, std::ops::Range<usize>)> {
        let info = self
            .tensors
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("missing required GGUF tensor `{name}`"))?;
        let rel_off = usize::try_from(info.offset)
            .with_context(|| format!("tensor `{name}` offset overflow"))?;
        let len = usize::try_from(info.byte_size)
            .with_context(|| format!("tensor `{name}` byte_size overflow"))?;
        let start = self
            .data_offset
            .checked_add(rel_off)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` start offset overflow"))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` end offset overflow"))?;
        let all = self.backing.as_slice();
        ensure!(
            end <= all.len(),
            "tensor `{name}` slice [{start}..{end}] out of bounds (len={})",
            all.len()
        );
        Ok((info, start..end))
    }

    /// Return the tensor descriptor and zero-copy mapped byte slice for `name`,
    /// bounds-checked against the mapped file length.
    pub fn tensor_bytes(&self, name: &str) -> Result<(&GgufTensorInfo, &[u8])> {
        let (info, range) = self.tensor_range(name)?;
        Ok((info, &self.backing.as_slice()[range]))
    }

    pub fn kv_str(&self, key: &str) -> Option<&str> {
        self.metadata.get(key).and_then(GgufValue::as_str)
    }

    pub fn kv_u32(&self, key: &str) -> Option<u32> {
        self.metadata.get(key).and_then(GgufValue::as_u32)
    }

    pub fn kv_u64(&self, key: &str) -> Option<u64> {
        self.metadata.get(key).and_then(GgufValue::as_u64)
    }

    pub fn kv_f32(&self, key: &str) -> Option<f32> {
        self.metadata.get(key).and_then(GgufValue::as_f32)
    }

    pub fn kv_bool(&self, key: &str) -> Option<bool> {
        self.metadata.get(key).and_then(GgufValue::as_bool)
    }

    pub fn kv_str_array(&self, key: &str) -> Option<&[String]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::String(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn kv_f32_array(&self, key: &str) -> Option<&[f32]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::F32(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn kv_i32_array(&self, key: &str) -> Option<&[i32]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::I32(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    /// Construct the embedded [`GgufTokenizer`] from this file's `tokenizer.ggml.*` metadata.
    pub fn load_tokenizer(&self) -> Result<GgufTokenizer> {
        GgufTokenizer::from_gguf(self)
    }
}

#[inline]
pub fn align_up(value: u64, alignment: u64) -> Option<u64> {
    if alignment == 0 || !alignment.is_power_of_two() {
        return None;
    }
    let mask = alignment - 1;
    value.checked_add(mask).map(|v| v & !mask)
}

// ============================================================================
// Bounds-checked slice cursor for GGUF header parsing
// ============================================================================

struct SliceCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> SliceCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[inline]
    fn pos(&self) -> usize {
        self.pos
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("GGUF cursor offset overflow"))?;
        ensure!(
            end <= self.data.len(),
            "unexpected EOF in GGUF header at byte {} (needed {len} bytes, total {})",
            self.pos,
            self.data.len()
        );
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_bytes(1)?[0] as i8)
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Result<u64> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self) -> Result<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f64(&mut self) -> Result<f64> {
        let b = self.read_bytes(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_string(&mut self) -> Result<String> {
        let raw_len = self.read_u64()?;
        let len = usize::try_from(raw_len)
            .map_err(|_| anyhow::anyhow!("GGUF string length {raw_len} overflows usize"))?;
        ensure!(
            len <= MAX_STRING_BYTES,
            "GGUF string length {len} exceeds safety limit {MAX_STRING_BYTES}"
        );
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_value(&mut self, val_type: u32, depth: usize) -> Result<GgufValue> {
        Ok(match val_type {
            0 => GgufValue::U8(self.read_u8()?),
            1 => GgufValue::I8(self.read_i8()?),
            2 => GgufValue::U16(self.read_u16()?),
            3 => GgufValue::I16(self.read_i16()?),
            4 => GgufValue::U32(self.read_u32()?),
            5 => GgufValue::I32(self.read_i32()?),
            6 => GgufValue::F32(self.read_f32()?),
            7 => GgufValue::Bool(self.read_u8()? != 0),
            8 => GgufValue::String(self.read_string()?),
            9 => GgufValue::Array(self.read_array(depth)?),
            10 => GgufValue::U64(self.read_u64()?),
            11 => GgufValue::I64(self.read_i64()?),
            12 => GgufValue::F64(self.read_f64()?),
            other => bail!("unknown GGUF metadata value type {other}"),
        })
    }

    fn read_array(&mut self, depth: usize) -> Result<GgufArray> {
        ensure!(
            depth < MAX_ARRAY_NESTING_DEPTH,
            "GGUF nested array depth exceeds safety cap {MAX_ARRAY_NESTING_DEPTH}"
        );
        let elem_type = self.read_u32()?;
        let raw_len = self.read_u64()?;
        let len = usize::try_from(raw_len)
            .map_err(|_| anyhow::anyhow!("GGUF array length {raw_len} overflows usize"))?;
        ensure!(
            len <= MAX_ARRAY_LEN,
            "GGUF array length {len} exceeds safety limit {MAX_ARRAY_LEN}"
        );
        Ok(match elem_type {
            0 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::U8(bytes.to_vec())
            }
            1 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::I8(bytes.iter().map(|&b| b as i8).collect())
            }
            2 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u16()?);
                }
                GgufArray::U16(v)
            }
            3 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i16()?);
                }
                GgufArray::I16(v)
            }
            4 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u32()?);
                }
                GgufArray::U32(v)
            }
            5 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i32()?);
                }
                GgufArray::I32(v)
            }
            6 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_f32()?);
                }
                GgufArray::F32(v)
            }
            7 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::Bool(bytes.iter().map(|&b| b != 0).collect())
            }
            8 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_string()?);
                }
                GgufArray::String(v)
            }
            9 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_array(depth + 1)?);
                }
                GgufArray::Nested(v)
            }
            10 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u64()?);
                }
                GgufArray::U64(v)
            }
            11 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i64()?);
                }
                GgufArray::I64(v)
            }
            12 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_f64()?);
                }
                GgufArray::F64(v)
            }
            other => bail!("unknown GGUF array element type {other}"),
        })
    }
}

// ============================================================================
// Embedded SentencePiece GGUF Tokenizer (exact special-token split + score BPE)
// ============================================================================

#[derive(Default)]
struct TrieNode {
    children: Vec<(u8, u32)>,
    /// `(token_id, is_control)`
    token: Option<(u32, bool)>,
}

struct SpecialTokenTrie {
    nodes: Vec<TrieNode>,
    start_byte: [bool; 256],
}

impl SpecialTokenTrie {
    fn new() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
            start_byte: [false; 256],
        }
    }

    fn insert(&mut self, piece: &str, id: u32, is_control: bool) {
        let bytes = piece.as_bytes();
        if bytes.is_empty() {
            return;
        }
        self.start_byte[bytes[0] as usize] = true;
        let mut cur = 0usize;
        for &b in bytes {
            let next = match self.nodes[cur]
                .children
                .binary_search_by_key(&b, |&(k, _)| k)
            {
                Ok(idx) => self.nodes[cur].children[idx].1 as usize,
                Err(ins_idx) => {
                    let new_id = self.nodes.len() as u32;
                    self.nodes.push(TrieNode::default());
                    self.nodes[cur].children.insert(ins_idx, (b, new_id));
                    new_id as usize
                }
            };
            cur = next;
        }
        if self.nodes[cur].token.is_none() {
            self.nodes[cur].token = Some((id, is_control));
        }
    }

    /// Return the longest matching special/user-defined token at the start of `bytes`.
    #[inline]
    fn longest_match(&self, bytes: &[u8], include_control: bool) -> Option<(usize, u32)> {
        if bytes.is_empty() || !self.start_byte[bytes[0] as usize] {
            return None;
        }
        let mut cur = 0usize;
        let mut best: Option<(usize, u32)> = None;
        for (i, &b) in bytes.iter().enumerate() {
            match self.nodes[cur]
                .children
                .binary_search_by_key(&b, |&(k, _)| k)
            {
                Ok(idx) => {
                    cur = self.nodes[cur].children[idx].1 as usize;
                    if let Some((tok_id, is_control)) = self.nodes[cur].token {
                        if include_control || !is_control {
                            best = Some((i + 1, tok_id));
                        }
                    }
                }
                Err(_) => break,
            }
        }
        best
    }
}

// ============================================================================
// GPT-2 Byte-Level BPE Lookup Tables & Pre-Tokenizer Scanner
// ============================================================================

const fn is_gpt2_direct_byte(b: usize) -> bool {
    (b >= 33 && b <= 126) || (b >= 161 && b <= 172) || (b >= 174 && b <= 255)
}

const fn build_gpt2_bytes_to_unicode() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut next_extra = 256u32;
    let mut b = 0usize;
    while b < 256 {
        let cp = if is_gpt2_direct_byte(b) {
            b as u32
        } else {
            let v = next_extra;
            next_extra += 1;
            v
        };
        table[b] = match char::from_u32(cp) {
            Some(ch) => ch,
            None => '\0',
        };
        b += 1;
    }
    table
}

const fn build_gpt2_unicode_to_byte() -> [Option<u8>; 324] {
    let fwd = build_gpt2_bytes_to_unicode();
    let mut inv = [None; 324];
    let mut b = 0usize;
    while b < 256 {
        let cp = fwd[b] as usize;
        if cp < inv.len() {
            inv[cp] = Some(b as u8);
        }
        b += 1;
    }
    inv
}

const GPT2_BYTES_TO_UNICODE: [char; 256] = build_gpt2_bytes_to_unicode();
const GPT2_UNICODE_TO_BYTE: [Option<u8>; 324] = build_gpt2_unicode_to_byte();

/// Return the bijective GPT-2 byte-to-Unicode lookup table
/// (`0x20` -> `'Ġ'`, `0x0A` -> `'Ċ'`, printable ASCII unchanged).
#[inline]
pub const fn gpt2_bytes_to_unicode() -> &'static [char; 256] {
    &GPT2_BYTES_TO_UNICODE
}

/// Map a GPT-2 byte-level BPE Unicode character back to its original raw byte.
#[inline]
pub const fn gpt2_unicode_to_byte(ch: char) -> Option<u8> {
    let cp = ch as u32;
    if cp < GPT2_UNICODE_TO_BYTE.len() as u32 {
        GPT2_UNICODE_TO_BYTE[cp as usize]
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct Gpt2PreConfig {
    /// Maximum consecutive Unicode digits per pre-token chunk (`1` for Qwen2/Qwen3.5,
    /// `3` for Llama3/LFM2/Inkling2, `usize::MAX` for classic GPT-2).
    max_digits: usize,
    /// Whether to split English contractions `(?i:'s|'t|'re|'ve|'m|'ll|'d)`.
    contractions: bool,
    /// Whether only ASCII `' '` can prefix `\p{L}+` (`true` for Inkling2 / classic GPT-2),
    /// versus any non-CR/LF/letter/digit char (`false` for Llama3 / LFM2 / Qwen2 / Qwen3.5).
    space_only_letter_prefix: bool,
}

impl Gpt2PreConfig {
    fn for_pre(pre: &str) -> Self {
        match pre.trim().to_ascii_lowercase().as_str() {
            "qwen2" | "qwen35" | "qwen3" | "deepseek-r1-qwen" => Self {
                max_digits: 1,
                contractions: true,
                space_only_letter_prefix: false,
            },
            "inkling2" | "inkling" => Self {
                max_digits: 3,
                contractions: false,
                space_only_letter_prefix: true,
            },
            "gpt-2" | "gpt2" | "mpt" | "refact" => Self {
                max_digits: usize::MAX,
                contractions: true,
                space_only_letter_prefix: true,
            },
            // Covers "lfm2", "lfm3", "llama3", "llama-bpe", "smollm", "deepseek-v3", "default", etc.
            _ => Self {
                max_digits: 3,
                contractions: true,
                space_only_letter_prefix: false,
            },
        }
    }
}

/// Split plain text (already stripped of special/control tokens) into GPT-2 BPE
/// pre-token chunks respecting `tokenizer.ggml.pre` (`lfm2`, `qwen35`, `inkling2`,
/// `llama3`, `qwen2`, `gpt2`, etc.).
fn pretokenize_gpt2<'a>(text: &'a str, pre: &str) -> Vec<&'a str> {
    if text.is_empty() {
        return Vec::new();
    }
    let cfg = Gpt2PreConfig::for_pre(pre);
    let mut chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = chars.len();
    chars.push((text.len(), '\0'));

    #[inline]
    fn is_letter(c: char) -> bool {
        c.is_alphabetic()
    }
    #[inline]
    fn is_number(c: char) -> bool {
        c.is_numeric()
    }
    #[inline]
    fn is_ws(c: char) -> bool {
        c.is_whitespace()
    }
    #[inline]
    fn is_nl(c: char) -> bool {
        matches!(c, '\r' | '\n')
    }

    let mut chunks: Vec<&'a str> = Vec::with_capacity(len / 4 + 4);
    let mut i = 0usize;

    while i < len {
        let c = chars[i].1;

        // 1. English contractions: (?i:'s|'t|'re|'ve|'m|'ll|'d)
        if cfg.contractions && c == '\'' && i + 1 < len {
            let c1 = chars[i + 1].1.to_ascii_lowercase();
            if i + 2 < len {
                let c2 = chars[i + 2].1.to_ascii_lowercase();
                if matches!((c1, c2), ('r', 'e') | ('v', 'e') | ('l', 'l')) {
                    chunks.push(&text[chars[i].0..chars[i + 3].0]);
                    i += 3;
                    continue;
                }
            }
            if matches!(c1, 's' | 't' | 'm' | 'd') {
                chunks.push(&text[chars[i].0..chars[i + 2].0]);
                i += 2;
                continue;
            }
        }

        // 2. Letters with optional prefix: [^\r\n\p{L}\p{N}]?\p{L}+ or  ?\p{L}+
        if is_letter(c) {
            let mut j = i + 1;
            while j < len && is_letter(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }
        if i + 1 < len && is_letter(chars[i + 1].1) {
            let prefix_ok = if cfg.space_only_letter_prefix {
                c == ' '
            } else {
                !is_nl(c) && !is_letter(c) && !is_number(c)
            };
            if prefix_ok {
                let mut j = i + 2;
                while j < len && is_letter(chars[j].1) {
                    j += 1;
                }
                chunks.push(&text[chars[i].0..chars[j].0]);
                i = j;
                continue;
            }
        }

        // 3. Numbers: \p{N}{1,max_digits}
        if is_number(c) {
            let mut j = i + 1;
            while j < len && (j - i) < cfg.max_digits && is_number(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }

        // 4. Punctuation/symbols with optional leading space and trailing newlines:
        //     ?[^\s\p{L}\p{N}]+[\r\n]*
        let is_punct = |ch: char| !is_ws(ch) && !is_letter(ch) && !is_number(ch);
        if is_punct(c) || (c == ' ' && i + 1 < len && is_punct(chars[i + 1].1)) {
            let mut j = if c == ' ' { i + 2 } else { i + 1 };
            while j < len && is_punct(chars[j].1) {
                j += 1;
            }
            while j < len && is_nl(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }

        // 5-7. Whitespace: \s*[\r\n]+ | \s+(?!\S) | \s+
        if is_ws(c) {
            let mut j = i;
            let mut last_nl: Option<usize> = None;
            while j < len && is_ws(chars[j].1) {
                if is_nl(chars[j].1) {
                    last_nl = Some(j);
                }
                j += 1;
            }
            if let Some(nl_idx) = last_nl {
                chunks.push(&text[chars[i].0..chars[nl_idx + 1].0]);
                i = nl_idx + 1;
                continue;
            }
            if j == len {
                chunks.push(&text[chars[i].0..chars[j].0]);
                i = j;
                continue;
            }
            if j - i > 1 {
                chunks.push(&text[chars[i].0..chars[j - 1].0]);
                i = j - 1;
                continue;
            }
            chunks.push(&text[chars[i].0..chars[i + 1].0]);
            i += 1;
            continue;
        }

        // Unreachable defensive fallback (advances by one character).
        chunks.push(&text[chars[i].0..chars[i + 1].0]);
        i += 1;
    }

    chunks
}

/// Embedded SentencePiece (`"llama"`) and GPT-2 byte-level BPE (`"gpt2"`)
/// tokenizer parsed directly from a GGUF file's `tokenizer.ggml.*` metadata.
pub struct GgufTokenizer {
    pub tokens: Vec<String>,
    pub scores: Vec<f32>,
    pub token_types: Vec<i32>,
    pub bos_id: u32,
    pub eos_id: u32,
    pub eot_id: Option<u32>,
    pub unk_id: u32,
    pub add_bos: bool,
    pub add_space_prefix: bool,
    model_kind: String,
    pre_tokenizer: String,
    token_to_id: HashMap<String, u32>,
    byte_tokens: [Option<u32>; 256],
    gpt2_byte_tokens: [Option<u32>; 256],
    bpe_merges: HashMap<(u32, u32), (u32, u32)>,
    special_trie: SpecialTokenTrie,
    all_eog_ids: Vec<u32>,
}

impl GgufTokenizer {
    /// Load tokenizer tables from a parsed [`GgufModelFile`].
    pub fn from_gguf(gguf: &GgufModelFile) -> Result<Self> {
        let model_kind = gguf
            .kv_str("tokenizer.ggml.model")
            .unwrap_or("llama")
            .to_string();
        let pre_tokenizer = gguf
            .kv_str("tokenizer.ggml.pre")
            .unwrap_or("default")
            .to_string();
        let is_gpt2 = model_kind.eq_ignore_ascii_case("gpt2");

        let tokens = gguf
            .kv_str_array("tokenizer.ggml.tokens")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `tokenizer.ggml.tokens` array"))?
            .to_vec();
        ensure!(!tokens.is_empty(), "GGUF vocabulary is empty");

        let scores = gguf
            .kv_f32_array("tokenizer.ggml.scores")
            .map(|s| s.to_vec())
            .unwrap_or_else(|| vec![0.0f32; tokens.len()]);
        ensure!(
            scores.len() == tokens.len(),
            "tokenizer.ggml.scores length {} != tokens length {}",
            scores.len(),
            tokens.len()
        );

        let token_types = gguf
            .kv_i32_array("tokenizer.ggml.token_type")
            .map(|s| s.to_vec())
            .unwrap_or_else(|| vec![TOKEN_TYPE_NORMAL; tokens.len()]);
        ensure!(
            token_types.len() == tokens.len(),
            "tokenizer.ggml.token_type length {} != tokens length {}",
            token_types.len(),
            tokens.len()
        );

        let merges = gguf
            .kv_str_array("tokenizer.ggml.merges")
            .map(|s| s.to_vec())
            .unwrap_or_default();

        let eos_id = gguf.kv_u32("tokenizer.ggml.eos_token_id").unwrap_or(1);
        let eot_id = gguf.kv_u32("tokenizer.ggml.eot_token_id");
        let bos_id = gguf
            .kv_u32("tokenizer.ggml.bos_token_id")
            .unwrap_or(if is_gpt2 { eos_id } else { 2 });
        let unk_id = gguf
            .kv_u32("tokenizer.ggml.unknown_token_id")
            .unwrap_or(if is_gpt2 { eos_id } else { 3 });
        let add_bos = gguf
            .kv_bool("tokenizer.ggml.add_bos_token")
            .unwrap_or(!is_gpt2);
        let add_space_prefix = gguf
            .kv_bool("tokenizer.ggml.add_space_prefix")
            .unwrap_or(!is_gpt2);

        Self::build(
            model_kind,
            pre_tokenizer,
            tokens,
            scores,
            token_types,
            &merges,
            bos_id,
            eos_id,
            eot_id,
            unk_id,
            add_bos,
            add_space_prefix,
        )
    }

    /// Construct a SentencePiece (`"llama"`) [`GgufTokenizer`] directly from
    /// vocabulary arrays (also used by unit tests).
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        tokens: Vec<String>,
        scores: Vec<f32>,
        token_types: Vec<i32>,
        bos_id: u32,
        eos_id: u32,
        unk_id: u32,
        add_bos: bool,
        add_space_prefix: bool,
    ) -> Result<Self> {
        Self::build(
            "llama".to_string(),
            "default".to_string(),
            tokens,
            scores,
            token_types,
            &[],
            bos_id,
            eos_id,
            None,
            unk_id,
            add_bos,
            add_space_prefix,
        )
    }

    /// Construct a GPT-2 byte-level BPE (`"gpt2"`) [`GgufTokenizer`] directly
    /// from vocabulary arrays and BPE merge pairs (`"tok_a tok_b"`).
    #[allow(clippy::too_many_arguments)]
    pub fn from_gpt2_parts(
        tokens: Vec<String>,
        token_types: Vec<i32>,
        merges: &[String],
        pre_tokenizer: &str,
        bos_id: u32,
        eos_id: u32,
        eot_id: Option<u32>,
        add_bos: bool,
    ) -> Result<Self> {
        let scores = vec![0.0f32; tokens.len()];
        Self::build(
            "gpt2".to_string(),
            pre_tokenizer.to_string(),
            tokens,
            scores,
            token_types,
            merges,
            bos_id,
            eos_id,
            eot_id,
            eos_id,
            add_bos,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        model_kind: String,
        pre_tokenizer: String,
        tokens: Vec<String>,
        scores: Vec<f32>,
        token_types: Vec<i32>,
        merges: &[String],
        bos_id: u32,
        eos_id: u32,
        eot_id: Option<u32>,
        unk_id: u32,
        add_bos: bool,
        add_space_prefix: bool,
    ) -> Result<Self> {
        ensure!(!tokens.is_empty(), "vocabulary must not be empty");
        ensure!(
            scores.len() == tokens.len() && token_types.len() == tokens.len(),
            "tokenizer arrays (tokens={}, scores={}, types={}) must have equal length",
            tokens.len(),
            scores.len(),
            token_types.len()
        );

        let is_gpt2 = model_kind.eq_ignore_ascii_case("gpt2");
        let mut token_to_id = HashMap::with_capacity(tokens.len());
        let mut byte_tokens = [None; 256];
        let mut gpt2_byte_tokens = [None; 256];
        let mut special_trie = SpecialTokenTrie::new();
        let mut all_eog_ids = vec![eos_id];
        if let Some(eot) = eot_id {
            if !all_eog_ids.contains(&eot) {
                all_eog_ids.push(eot);
            }
        }

        for (idx, (tok, &ttype)) in tokens.iter().zip(token_types.iter()).enumerate() {
            let id = idx as u32;
            if ttype == TOKEN_TYPE_NORMAL {
                token_to_id.entry(tok.clone()).or_insert(id);
                if is_gpt2 {
                    let mut it = tok.chars();
                    if let (Some(ch), None) = (it.next(), it.next()) {
                        if let Some(b) = gpt2_unicode_to_byte(ch) {
                            gpt2_byte_tokens[b as usize].get_or_insert(id);
                        }
                    }
                }
            }

            if ttype == TOKEN_TYPE_BYTE || parse_byte_token(tok).is_some() {
                if let Some(b) = parse_byte_token(tok) {
                    if byte_tokens[b as usize].is_none() || ttype == TOKEN_TYPE_BYTE {
                        byte_tokens[b as usize] = Some(id);
                    }
                }
            }

            if ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_USER_DEFINED {
                special_trie.insert(tok, id, ttype == TOKEN_TYPE_CONTROL);
            }

            let is_known_eog = matches!(
                tok.as_str(),
                "<eos>"
                    | "<end_of_turn>"
                    | "<turn|>"
                    | "<|im_end|>"
                    | "<|endoftext|>"
                    | "<|eot_id|>"
                    | "<|end_of_text|>"
            ) || (ttype == TOKEN_TYPE_CONTROL
                && tok.as_str() == "<start_function_response>");
            if is_known_eog
                && (ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_USER_DEFINED)
                && !all_eog_ids.contains(&id)
            {
                all_eog_ids.push(id);
            }
        }

        let is_gemma4_bpe = model_kind.eq_ignore_ascii_case("gemma4");
        let use_bpe_merges = (is_gpt2 || is_gemma4_bpe) && !merges.is_empty();
        let mut bpe_merges = if use_bpe_merges {
            HashMap::with_capacity(merges.len())
        } else {
            HashMap::new()
        };
        if use_bpe_merges {
            let mut merged_buf = String::with_capacity(64);
            for (rank, entry) in merges.iter().enumerate() {
                let Some((left, right)) = entry.split_once(' ') else {
                    continue;
                };
                let (Some(&left_id), Some(&right_id)) =
                    (token_to_id.get(left), token_to_id.get(right))
                else {
                    continue;
                };
                merged_buf.clear();
                merged_buf.push_str(left);
                merged_buf.push_str(right);
                if let Some(&merged_id) = token_to_id.get(merged_buf.as_str()) {
                    bpe_merges
                        .entry((left_id, right_id))
                        .or_insert((rank as u32, merged_id));
                }
            }
        }

        Ok(Self {
            tokens,
            scores,
            token_types,
            bos_id,
            eos_id,
            eot_id,
            unk_id,
            add_bos,
            add_space_prefix,
            model_kind,
            pre_tokenizer,
            token_to_id,
            byte_tokens,
            gpt2_byte_tokens,
            bpe_merges,
            special_trie,
            all_eog_ids,
        })
    }

    pub fn vocab_size(&self) -> usize {
        self.tokens.len()
    }

    /// Return the GGUF tokenizer model identifier (e.g. `"llama"` or `"gpt2"`).
    #[inline]
    pub fn model_kind(&self) -> &str {
        &self.model_kind
    }

    /// Return the GGUF pre-tokenizer preset (e.g. `"default"`, `"lfm2"`, `"qwen35"`, `"inkling2"`).
    #[inline]
    pub fn pre_tokenizer(&self) -> &str {
        &self.pre_tokenizer
    }

    /// True when this tokenizer uses GPT-2 byte-level BPE (`tokenizer.ggml.model == "gpt2"`).
    #[inline]
    pub fn is_gpt2(&self) -> bool {
        self.model_kind.eq_ignore_ascii_case("gpt2")
    }

    /// Return true when `id` is an end-of-generation token (`eos_id`, `eot_id`,
    /// `<eos>`, `<end_of_turn>`, `<|im_end|>`, `<|endoftext|>`, etc.).
    #[inline]
    pub fn is_eog(&self, id: u32) -> bool {
        self.all_eog_ids.contains(&id)
    }

    /// Return all recognized end-of-generation token IDs for this vocabulary.
    pub fn eog_ids(&self) -> &[u32] {
        &self.all_eog_ids
    }

    /// Encode `text` into token IDs using `self.add_bos` and special-token parsing.
    ///
    /// If `self.add_bos` is true and `text` already begins with the `<bos>`
    /// control token, `<bos>` is NOT duplicated.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        self.encode_with_options(text, self.add_bos, true)
    }

    /// Encode `text` with explicit control over BOS insertion and special-token splitting.
    pub fn encode_with_options(&self, text: &str, add_bos: bool, parse_special: bool) -> Vec<u32> {
        enum Segment<'a> {
            Special(u32),
            Text(&'a str),
        }

        let mut segments: Vec<Segment<'_>> = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0usize;
        let mut seg_start = 0usize;

        while i < bytes.len() {
            if let Some((match_len, tok_id)) =
                self.special_trie.longest_match(&bytes[i..], parse_special)
            {
                if seg_start < i {
                    segments.push(Segment::Text(&text[seg_start..i]));
                }
                segments.push(Segment::Special(tok_id));
                i += match_len;
                seg_start = i;
                continue;
            }
            // Advance by one UTF-8 character boundary.
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        if seg_start < bytes.len() {
            segments.push(Segment::Text(&text[seg_start..]));
        }

        let mut out = Vec::with_capacity(text.len() / 3 + 4);
        if add_bos {
            let already_has_bos = matches!(
                segments.first(),
                Some(Segment::Special(id)) if *id == self.bos_id
            );
            if !already_has_bos {
                out.push(self.bos_id);
            }
        }

        let is_gpt2 = self.is_gpt2();
        let is_gemma4_bpe =
            self.model_kind.eq_ignore_ascii_case("gemma4") && !self.bpe_merges.is_empty();
        let mut is_first_text = true;
        for seg in segments {
            match seg {
                Segment::Special(id) => {
                    out.push(id);
                    if id != self.bos_id {
                        is_first_text = false;
                    }
                }
                Segment::Text(fragment) => {
                    if is_gpt2 {
                        self.encode_gpt2_text(fragment, &mut out);
                    } else if is_gemma4_bpe {
                        self.encode_gemma4_bpe_text(fragment, is_first_text, &mut out);
                    } else {
                        self.encode_spm_text(fragment, is_first_text, &mut out);
                    }
                    is_first_text = false;
                }
            }
        }
        out
    }

    fn encode_gpt2_text(&self, fragment: &str, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        for chunk in pretokenize_gpt2(fragment, &self.pre_tokenizer) {
            self.encode_gpt2_chunk(chunk, out);
        }
    }

    fn encode_gpt2_chunk(&self, chunk: &str, out: &mut Vec<u32>) {
        let raw = chunk.as_bytes();
        if raw.is_empty() {
            return;
        }
        if raw.len() == 1 {
            let b = raw[0] as usize;
            out.push(
                self.gpt2_byte_tokens[b]
                    .or(self.byte_tokens[b])
                    .unwrap_or(self.unk_id),
            );
            return;
        }

        #[derive(Clone, Copy)]
        struct BpeSymbol {
            prev: isize,
            next: isize,
            id: u32,
            alive: bool,
            version: u32,
        }

        #[derive(Clone, Copy, Eq, PartialEq)]
        struct BpeCandidate {
            rank: u32,
            left: usize,
            right: usize,
            left_ver: u32,
            right_ver: u32,
            merged_id: u32,
        }

        impl PartialOrd for BpeCandidate {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for BpeCandidate {
            fn cmp(&self, other: &Self) -> Ordering {
                // Lower merge rank wins; ties broken by smaller left position.
                other
                    .rank
                    .cmp(&self.rank)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let n = raw.len();
        let mut symbols: Vec<BpeSymbol> = Vec::with_capacity(n);
        for (idx, &b) in raw.iter().enumerate() {
            let id = self.gpt2_byte_tokens[b as usize]
                .or(self.byte_tokens[b as usize])
                .unwrap_or(self.unk_id);
            symbols.push(BpeSymbol {
                prev: idx as isize - 1,
                next: if idx + 1 < n { idx as isize + 1 } else { -1 },
                id,
                alive: true,
                version: 0,
            });
        }

        let mut heap: BinaryHeap<BpeCandidate> = BinaryHeap::with_capacity(n);
        let try_push = |left: usize,
                        right: usize,
                        symbols: &[BpeSymbol],
                        heap: &mut BinaryHeap<BpeCandidate>| {
            let lsym = symbols[left];
            let rsym = symbols[right];
            if !lsym.alive || !rsym.alive {
                return;
            }
            if let Some(&(rank, merged_id)) = self.bpe_merges.get(&(lsym.id, rsym.id)) {
                heap.push(BpeCandidate {
                    rank,
                    left,
                    right,
                    left_ver: lsym.version,
                    right_ver: rsym.version,
                    merged_id,
                });
            }
        };

        for idx in 0..n - 1 {
            try_push(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(cand) = heap.pop() {
            let lsym = symbols[cand.left];
            let rsym = symbols[cand.right];
            if !lsym.alive
                || !rsym.alive
                || lsym.next != cand.right as isize
                || lsym.version != cand.left_ver
                || rsym.version != cand.right_ver
            {
                continue;
            }

            symbols[cand.left].id = cand.merged_id;
            symbols[cand.left].version = symbols[cand.left].version.wrapping_add(1);
            symbols[cand.right].alive = false;
            let after_right = rsym.next;
            symbols[cand.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = cand.left as isize;
            }

            let before_left = symbols[cand.left].prev;
            if before_left >= 0 {
                try_push(before_left as usize, cand.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push(cand.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.alive {
                out.push(sym.id);
            }
            cur = sym.next;
        }
    }

    fn encode_gemma4_bpe_text(&self, fragment: &str, is_first_text: bool, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        let mut escaped = String::with_capacity(fragment.len() + 8);
        if self.add_space_prefix && is_first_text && !fragment.starts_with(SPIECE_UNDERLINE) {
            escaped.push(SPIECE_UNDERLINE);
        }
        for ch in fragment.chars() {
            if ch == ' ' {
                escaped.push(SPIECE_UNDERLINE);
            } else {
                escaped.push(ch);
            }
        }
        // Gemma 4 SPM-style BPE pre-tokenizer splits only on newline runs (`[^\n]+|[\n]+`).
        let bytes = escaped.as_bytes();
        let mut start = 0usize;
        while start < bytes.len() {
            let is_nl = bytes[start] == b'\n';
            let mut end = start + 1;
            while end < bytes.len() && (bytes[end] == b'\n') == is_nl {
                end += 1;
            }
            self.encode_gemma4_bpe_chunk(&escaped[start..end], out);
            start = end;
        }
    }

    fn encode_gemma4_bpe_chunk(&self, chunk: &str, out: &mut Vec<u32>) {
        if chunk.is_empty() {
            return;
        }

        #[derive(Clone, Copy)]
        struct BpeSymbol {
            prev: isize,
            next: isize,
            id: u32,
            alive: bool,
            version: u32,
        }

        #[derive(Clone, Copy, Eq, PartialEq)]
        struct BpeCandidate {
            rank: u32,
            left: usize,
            right: usize,
            left_ver: u32,
            right_ver: u32,
            merged_id: u32,
        }

        impl PartialOrd for BpeCandidate {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for BpeCandidate {
            fn cmp(&self, other: &Self) -> Ordering {
                other
                    .rank
                    .cmp(&self.rank)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let mut symbols: Vec<BpeSymbol> = Vec::with_capacity(chunk.len());
        let mut char_buf = [0u8; 4];
        for ch in chunk.chars() {
            let s = ch.encode_utf8(&mut char_buf);
            if let Some(&id) = self.token_to_id.get(s) {
                let idx = symbols.len() as isize;
                symbols.push(BpeSymbol {
                    prev: idx - 1,
                    next: idx + 1,
                    id,
                    alive: true,
                    version: 0,
                });
            } else {
                for &b in s.as_bytes() {
                    let id = self.byte_tokens[b as usize].unwrap_or(self.unk_id);
                    let idx = symbols.len() as isize;
                    symbols.push(BpeSymbol {
                        prev: idx - 1,
                        next: idx + 1,
                        id,
                        alive: true,
                        version: 0,
                    });
                }
            }
        }
        if symbols.is_empty() {
            return;
        }
        if let Some(last) = symbols.last_mut() {
            last.next = -1;
        }
        if symbols.len() == 1 {
            out.push(symbols[0].id);
            return;
        }

        let mut heap: BinaryHeap<BpeCandidate> = BinaryHeap::new();
        let try_push = |left: usize,
                        right: usize,
                        symbols: &[BpeSymbol],
                        heap: &mut BinaryHeap<BpeCandidate>| {
            let lsym = symbols[left];
            let rsym = symbols[right];
            if !lsym.alive || !rsym.alive {
                return;
            }
            if let Some(&(rank, merged_id)) = self.bpe_merges.get(&(lsym.id, rsym.id)) {
                heap.push(BpeCandidate {
                    rank,
                    left,
                    right,
                    left_ver: lsym.version,
                    right_ver: rsym.version,
                    merged_id,
                });
            }
        };

        for idx in 0..symbols.len() - 1 {
            try_push(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(cand) = heap.pop() {
            let lsym = symbols[cand.left];
            let rsym = symbols[cand.right];
            if !lsym.alive
                || !rsym.alive
                || lsym.next != cand.right as isize
                || lsym.version != cand.left_ver
                || rsym.version != cand.right_ver
            {
                continue;
            }

            symbols[cand.left].id = cand.merged_id;
            symbols[cand.left].version = symbols[cand.left].version.wrapping_add(1);
            symbols[cand.right].alive = false;
            let after_right = rsym.next;
            symbols[cand.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = cand.left as isize;
            }

            let before_left = symbols[cand.left].prev;
            if before_left >= 0 {
                try_push(before_left as usize, cand.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push(cand.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.alive {
                out.push(sym.id);
            }
            cur = sym.next;
        }
    }

    fn encode_spm_text(&self, fragment: &str, is_first_text: bool, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        let mut escaped = String::with_capacity(fragment.len() + 8);
        if self.add_space_prefix && is_first_text && !fragment.starts_with(SPIECE_UNDERLINE) {
            escaped.push(SPIECE_UNDERLINE);
        }
        for ch in fragment.chars() {
            if ch == ' ' {
                escaped.push(SPIECE_UNDERLINE);
            } else {
                escaped.push(ch);
            }
        }
        self.encode_spm_escaped(&escaped, out);
    }

    fn encode_spm_escaped(&self, text: &str, out: &mut Vec<u32>) {
        #[derive(Clone, Copy)]
        struct Symbol {
            prev: isize,
            next: isize,
            start: usize,
            len: usize,
        }

        #[derive(Clone, Copy)]
        struct Bigram {
            score: f32,
            left: usize,
            right: usize,
            size: usize,
        }

        impl PartialEq for Bigram {
            fn eq(&self, other: &Self) -> bool {
                self.left == other.left
                    && self.right == other.right
                    && self.size == other.size
                    && self.score.to_bits() == other.score.to_bits()
            }
        }

        impl Eq for Bigram {}

        impl PartialOrd for Bigram {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for Bigram {
            fn cmp(&self, other: &Self) -> Ordering {
                // Higher score wins; ties broken by smaller left position.
                self.score
                    .total_cmp(&other.score)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let mut symbols: Vec<Symbol> = Vec::with_capacity(text.len());
        let mut offset = 0usize;
        for ch in text.chars() {
            let len = ch.len_utf8();
            let idx = symbols.len() as isize;
            symbols.push(Symbol {
                prev: idx - 1,
                next: idx + 1,
                start: offset,
                len,
            });
            offset += len;
        }
        if symbols.is_empty() {
            return;
        }
        if let Some(last) = symbols.last_mut() {
            last.next = -1;
        }

        let mut heap: BinaryHeap<Bigram> = BinaryHeap::new();
        let try_push_bigram =
            |left: usize, right: usize, symbols: &[Symbol], heap: &mut BinaryHeap<Bigram>| {
                let lsym = symbols[left];
                let rsym = symbols[right];
                if lsym.len == 0 || rsym.len == 0 {
                    return;
                }
                let merged_len = lsym.len + rsym.len;
                let candidate = &text[lsym.start..lsym.start + merged_len];
                if let Some(&id) = self.token_to_id.get(candidate) {
                    let score = self.scores[id as usize];
                    heap.push(Bigram {
                        score,
                        left,
                        right,
                        size: merged_len,
                    });
                }
            };

        for idx in 0..symbols.len().saturating_sub(1) {
            try_push_bigram(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(bigram) = heap.pop() {
            let lsym = symbols[bigram.left];
            let rsym = symbols[bigram.right];
            if lsym.len == 0
                || rsym.len == 0
                || lsym.next != bigram.right as isize
                || lsym.len + rsym.len != bigram.size
            {
                continue;
            }

            symbols[bigram.left].len += rsym.len;
            symbols[bigram.right].len = 0;
            let after_right = rsym.next;
            symbols[bigram.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = bigram.left as isize;
            }

            let before_left = symbols[bigram.left].prev;
            if before_left >= 0 {
                try_push_bigram(before_left as usize, bigram.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push_bigram(bigram.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.len > 0 {
                let piece = &text[sym.start..sym.start + sym.len];
                if let Some(&id) = self.token_to_id.get(piece) {
                    out.push(id);
                } else {
                    for &b in piece.as_bytes() {
                        out.push(self.byte_tokens[b as usize].unwrap_or(self.unk_id));
                    }
                }
            }
            cur = sym.next;
        }
    }

    /// Append the decoded raw UTF-8 bytes of a single token `id` into `bytes`.
    ///
    /// Used by both [`Self::decode`] and incremental streaming generation so
    /// multi-byte UTF-8 characters split across adjacent tokens assemble cleanly.
    pub fn decode_token_bytes(&self, id: u32, include_special: bool, bytes: &mut Vec<u8>) {
        let idx = id as usize;
        if idx >= self.tokens.len() {
            return;
        }
        let ttype = self.token_types[idx];
        let piece = &self.tokens[idx];

        if ttype == TOKEN_TYPE_CONTROL {
            if include_special {
                bytes.extend_from_slice(piece.as_bytes());
            }
            return;
        }

        if self.is_gpt2() {
            if ttype == TOKEN_TYPE_USER_DEFINED {
                bytes.extend_from_slice(piece.as_bytes());
                return;
            }
            for ch in piece.chars() {
                if let Some(b) = gpt2_unicode_to_byte(ch) {
                    bytes.push(b);
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
            return;
        }

        if ttype == TOKEN_TYPE_BYTE {
            if let Some(b) = parse_byte_token(piece) {
                bytes.push(b);
                return;
            }
        }

        if piece.contains(SPIECE_UNDERLINE) {
            for ch in piece.chars() {
                if ch == SPIECE_UNDERLINE {
                    bytes.push(b' ');
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        } else {
            bytes.extend_from_slice(piece.as_bytes());
        }
    }

    /// Losslessly decode `ids` back to UTF-8 text:
    /// - SentencePiece mode (`"llama"`): maps `▁` (`\u{2581}`) to `' '` and
    ///   `<0xXX>` byte tokens to raw UTF-8 bytes.
    /// - GPT-2 BPE mode (`"gpt2"`): maps GPT-2 byte-level Unicode characters
    ///   (`'Ġ'` -> `' '`, `'Ċ'` -> `'\n'`, etc.) back to exact raw UTF-8 bytes.
    ///
    /// Control tokens (`token_type == 3`, e.g. `<bos>`, `<eos>`, `<|im_start|>`,
    /// `<|im_end|>`) are preserved when `include_special` is `true` and stripped
    /// when `false`. User-defined tokens (`token_type == 4`) are always emitted.
    pub fn decode(&self, ids: &[u32], include_special: bool) -> String {
        let mut bytes: Vec<u8> = Vec::with_capacity(ids.len() * 4);
        for &id in ids {
            self.decode_token_bytes(id, include_special, &mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Parse a SentencePiece byte-fallback token string of the exact form `<0xXX>`.
#[inline]
pub fn parse_byte_token(piece: &str) -> Option<u8> {
    let b = piece.as_bytes();
    if b.len() != 6 || &b[0..3] != b"<0x" || b[5] != b'>' {
        return None;
    }
    let hi = hex_nibble(b[3])?;
    let lo = hex_nibble(b[4])?;
    Some((hi << 4) | lo)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_gpt2_tokenizer(pre: &str) -> GgufTokenizer {
        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = Vec::new();
        let mut token_types: Vec<i32> = Vec::new();

        // 0..256: all 256 byte-level GPT-2 Unicode tokens.
        for &ch in table.iter() {
            tokens.push(ch.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }

        // Merged vocabulary tokens (256..).
        let merged_vocab = [
            "us",
            "er",
            "user",
            "Wh",
            "at",
            "What",
            "Ġi",
            "Ġis",
            "as",
            "si",
            "st",
            "an",
            "assi",
            "stan",
            "stant",
            "assistant",
            "Ġ*",
            "12",
            "123",
            "45",
            "456",
            "Ġw",
            "or",
            "ld",
            "Ġwor",
            "Ġworld",
            "'t",
            "Do",
            "Don",
            // UTF-8 multi-byte sequence for 🚀 (0xF0, 0x9F, 0x9A, 0x80) split in two merges:
            // 0xF0='ð', 0x9F='Ł', 0x9A='ļ', 0x80='Ģ'
            "\u{00F0}\u{0141}",
            "\u{013C}\u{0122}",
            "\u{00F0}\u{0141}\u{013C}\u{0122}",
        ];
        for tok in merged_vocab {
            tokens.push(tok.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }

        // Control and user-defined special tokens.
        let specials = [
            ("<|startoftext|>", TOKEN_TYPE_CONTROL),
            ("<|endoftext|>", TOKEN_TYPE_CONTROL),
            ("<|im_start|>", TOKEN_TYPE_CONTROL),
            ("<|im_end|>", TOKEN_TYPE_CONTROL),
            ("<|message_model|>", TOKEN_TYPE_CONTROL),
            ("<|content_invoke_tool_json|>", TOKEN_TYPE_CONTROL),
            ("<think>", TOKEN_TYPE_USER_DEFINED),
            ("</think>", TOKEN_TYPE_USER_DEFINED),
        ];
        let special_base = tokens.len() as u32;
        for (tok, ttype) in specials {
            tokens.push(tok.to_string());
            token_types.push(ttype);
        }

        let merges: Vec<String> = [
            "u s",
            "e r",
            "us er",
            "W h",
            "a t",
            "Wh at",
            "Ġ i",
            "Ġi s",
            "a s",
            "s i",
            "s t",
            "a n",
            "as si",
            "st an",
            "stan t",
            "assi stant",
            "Ġ *",
            "1 2",
            "12 3",
            "4 5",
            "45 6",
            "Ġ w",
            "o r",
            "l d",
            "Ġw or",
            "Ġwor ld",
            "' t",
            "D o",
            "Do n",
            "\u{00F0} \u{0141}",
            "\u{013C} \u{0122}",
            "\u{00F0}\u{0141} \u{013C}\u{0122}",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let bos_id = special_base; // <|startoftext|>
        let eos_id = special_base + 3; // <|im_end|>
        let eot_id = Some(special_base + 1); // <|endoftext|>

        GgufTokenizer::from_gpt2_parts(
            tokens,
            token_types,
            &merges,
            pre,
            bos_id,
            eos_id,
            eot_id,
            false,
        )
        .expect("construct synthetic GPT-2 BPE tokenizer")
    }

    #[test]
    fn gpt2_byte_unicode_table_is_exact_bijection() {
        let fwd = gpt2_bytes_to_unicode();
        assert_eq!(fwd[b' ' as usize], 'Ġ');
        assert_eq!(fwd[b'\n' as usize], 'Ċ');
        assert_eq!(fwd[b'\t' as usize], 'ĉ');
        assert_eq!(fwd[b'\r' as usize], 'č');
        assert_eq!(fwd[b'!' as usize], '!');
        assert_eq!(fwd[b'~' as usize], '~');
        assert_eq!(fwd[0x00], '\u{0100}');
        assert_eq!(fwd[0xAD], '\u{0143}');

        let mut seen = [false; 256];
        for (b, &ch) in fwd.iter().enumerate() {
            let back = gpt2_unicode_to_byte(ch).expect("every mapped char must invert");
            assert_eq!(back as usize, b, "round-trip failed for byte {b:#04x}");
            assert!(!seen[back as usize], "duplicate inverse mapping for {b}");
            seen[back as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(gpt2_unicode_to_byte('🚀'), None);
    }

    #[test]
    fn gpt2_bpe_roundtrip_special_tokens_and_eog_detection() {
        let tok = build_synthetic_gpt2_tokenizer("lfm2");
        assert_eq!(tok.model_kind(), "gpt2");
        assert_eq!(tok.pre_tokenizer(), "lfm2");
        assert!(tok.is_gpt2());

        let im_start_id = tok.tokens.iter().position(|t| t == "<|im_start|>").unwrap() as u32;
        let im_end_id = tok.tokens.iter().position(|t| t == "<|im_end|>").unwrap() as u32;
        let eot_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|endoftext|>")
            .unwrap() as u32;
        let msg_model_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|message_model|>")
            .unwrap() as u32;
        let invoke_tool_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|content_invoke_tool_json|>")
            .unwrap() as u32;
        let think_id = tok.tokens.iter().position(|t| t == "<think>").unwrap() as u32;

        // EOG detection includes eos_id, eot_id, <|im_end|>, and <|endoftext|>.
        assert!(tok.is_eog(im_end_id));
        assert!(tok.is_eog(eot_id));
        assert!(!tok.is_eog(im_start_id));
        assert!(!tok.is_eog(msg_model_id));

        // Multi-turn ChatML + emoji + contraction + numbers + Inkling control tokens.
        let prompt = "<|im_start|>user\nWhat is 6 * 7? Don't 123456 🚀<|im_end|>\n<|im_start|>assistant\n<think>world</think><|message_model|><|content_invoke_tool_json|>";
        let ids = tok.encode(prompt);

        assert_eq!(ids[0], im_start_id, "<|im_start|> must tokenize atomically");
        assert!(
            ids.contains(&im_end_id),
            "<|im_end|> must tokenize atomically"
        );
        assert!(
            ids.contains(&msg_model_id),
            "<|message_model|> must tokenize atomically"
        );
        assert!(
            ids.contains(&invoke_tool_id),
            "<|content_invoke_tool_json|> must tokenize atomically"
        );
        assert!(ids.contains(&think_id), "<think> must tokenize atomically");

        // Verify exact BPE merges fired ("What", "Ġis", "Ġ*", "assistant", "Don", "'t", "123", "456", "🚀").
        let decoded_pieces: Vec<&str> = ids
            .iter()
            .map(|&id| tok.tokens[id as usize].as_str())
            .collect();
        assert!(decoded_pieces.contains(&"What"));
        assert!(decoded_pieces.contains(&"Ġis"));
        assert!(decoded_pieces.contains(&"Ġ*"));
        assert!(decoded_pieces.contains(&"assistant"));
        assert!(decoded_pieces.contains(&"Don"));
        assert!(decoded_pieces.contains(&"'t"));
        assert!(decoded_pieces.contains(&"123"));
        assert!(decoded_pieces.contains(&"456"));
        assert!(decoded_pieces.contains(&"\u{00F0}\u{0141}\u{013C}\u{0122}"));

        // Lossless decode with special tokens preserved vs control tokens stripped.
        assert_eq!(tok.decode(&ids, true), prompt);
        assert_eq!(
            tok.decode(&ids, false),
            "user\nWhat is 6 * 7? Don't 123456 🚀\nassistant\n<think>world</think>"
        );

        // Qwen3.5 preset splits digits individually (1, 2, 3, 4, 5, 6), never merging "123".
        let qwen_tok = build_synthetic_gpt2_tokenizer("qwen35");
        let qwen_ids = qwen_tok.encode("123456");
        assert_eq!(qwen_ids.len(), 6);
        assert_eq!(qwen_tok.decode(&qwen_ids, false), "123456");
    }

    #[test]
    fn gpt2_bpe_rank_order_and_tie_breaking() {
        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = table.iter().map(|c| c.to_string()).collect();
        let mut token_types = vec![TOKEN_TYPE_NORMAL; tokens.len()];
        tokens.push("aa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        tokens.push("aaa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        tokens.push("aaaa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);

        // Lower rank ("a a" = 0) merges leftmost pairs first -> "aaaa" -> ("aa", "aa") -> "aaaa" (rank 1),
        // even though ("aa", "a") exists at worse rank 2.
        let merges = vec!["a a".to_string(), "aa aa".to_string(), "aa a".to_string()];
        let tok =
            GgufTokenizer::from_gpt2_parts(tokens, token_types, &merges, "lfm2", 0, 0, None, false)
                .unwrap();

        let ids4 = tok.encode("aaaa");
        assert_eq!(ids4.len(), 1);
        assert_eq!(tok.tokens[ids4[0] as usize], "aaaa");

        let ids3 = tok.encode("aaa");
        assert_eq!(ids3.len(), 1);
        assert_eq!(tok.tokens[ids3[0] as usize], "aaa");
        assert_eq!(tok.decode(&ids3, false), "aaa");
    }

    fn build_minimal_gguf_bytes(tensor_name: &str, f32_values: &[f32]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&GGUF_MAGIC);
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&1u64.to_le_bytes()); // tensor_count = 1
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1

        // KV: general.architecture = "gemma3"
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING
        let val = b"gemma3";
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);

        // Tensor header: 1D F32 tensor at offset 0.
        buf.extend_from_slice(&(tensor_name.len() as u64).to_le_bytes());
        buf.extend_from_slice(tensor_name.as_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes()); // n_dims = 1
        buf.extend_from_slice(&(f32_values.len() as u64).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // GGML_TYPE_F32
        buf.extend_from_slice(&0u64.to_le_bytes()); // offset = 0

        // Align to 32 bytes.
        let rem = buf.len() % 32;
        if rem != 0 {
            buf.resize(buf.len() + (32 - rem), 0);
        }
        for &v in f32_values {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf
    }

    #[test]
    fn open_file_uses_zero_copy_mmap_on_unix_and_windows() {
        let values = [1.25f32, -2.5, 3.75, 42.0];
        let bytes = build_minimal_gguf_bytes("test.weight", &values);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minimal.gguf");
        std::fs::write(&path, &bytes).unwrap();

        let model = GgufModelFile::open(&path).unwrap();
        #[cfg(any(unix, windows))]
        assert!(
            model.is_mmap(),
            "expected zero-copy OS memory mapping on Unix and Windows"
        );
        assert_eq!(model.version(), 3);
        assert_eq!(model.kv_str("general.architecture"), Some("gemma3"));
        let (info, raw) = model.tensor_bytes("test.weight").unwrap();
        assert_eq!(info.dims, vec![values.len() as u64]);
        let decoded: Vec<f32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        assert_eq!(decoded, values);
    }

    #[test]
    fn corrupted_and_truncated_gguf_inputs_fail_cleanly_without_panic() {
        // Empty, bad magic, truncated header, absurd counts, truncated tensor payload.
        assert!(GgufModelFile::from_bytes(Vec::new()).is_err());
        assert!(GgufModelFile::from_bytes(b"NOPE1234567890123456".to_vec()).is_err());

        let valid = build_minimal_gguf_bytes("w", &[1.0, 2.0, 3.0, 4.0]);
        for cut in [4usize, 12, 24, valid.len() - 4] {
            assert!(
                GgufModelFile::from_bytes(valid[..cut].to_vec()).is_err(),
                "truncated GGUF at byte {cut} should error cleanly"
            );
        }

        // Absurd KV count must be rejected by MAX_KV_COUNT guard.
        let mut bad_kv = Vec::new();
        bad_kv.extend_from_slice(&GGUF_MAGIC);
        bad_kv.extend_from_slice(&3u32.to_le_bytes());
        bad_kv.extend_from_slice(&0u64.to_le_bytes());
        bad_kv.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(GgufModelFile::from_bytes(bad_kv).is_err());
    }
}
