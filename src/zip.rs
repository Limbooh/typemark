//! 最小的 ZIP 读写，只够 Word 的 .docx 用。写出的条目用 deflate 压缩；读的时候按中央目录取条目，
//! 支持存储和 deflate 两种压缩，不支持加密和 ZIP64。

use std::collections::HashMap;

use crate::tr;

#[derive(Default)]
pub struct Writer {
    entries: Vec<Entry>,
}

struct Entry {
    name: String,
    /// 压缩后的数据与压缩方式（0 原样存储，8 deflate）。
    data: Vec<u8>,
    method: u16,
    /// 压缩前的大小。
    size: u32,
    crc: u32,
    offset: u32,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 加一个条目。`compress` 为假时原样存储（本来就已压缩的图片）。
    pub fn push(&mut self, name: &str, data: Vec<u8>, compress: bool) {
        let crc = crc32fast::hash(&data);
        let size = data.len() as u32;
        let (data, method) = if compress {
            let packed = miniz_oxide::deflate::compress_to_vec(&data, 6);
            if packed.len() < data.len() { (packed, 8) } else { (data, 0) }
        } else {
            (data, 0)
        };
        self.entries.push(Entry { name: name.to_string(), data, method, size, crc, offset: 0 });
    }

    pub fn finish(mut self) -> Vec<u8> {
        let mut out = Vec::new();
        for entry in &mut self.entries {
            entry.offset = out.len() as u32;
            let name = entry.name.as_bytes();
            put32(&mut out, 0x0403_4B50);
            put16(&mut out, 20);
            put16(&mut out, 0x0800);
            put16(&mut out, entry.method);
            put16(&mut out, 0);
            put16(&mut out, 0x21);
            put32(&mut out, entry.crc);
            put32(&mut out, entry.data.len() as u32);
            put32(&mut out, entry.size);
            put16(&mut out, name.len() as u16);
            put16(&mut out, 0);
            out.extend_from_slice(name);
            out.extend_from_slice(&entry.data);
        }
        let directory = out.len() as u32;
        for entry in &self.entries {
            let name = entry.name.as_bytes();
            put32(&mut out, 0x0201_4B50);
            put16(&mut out, 20);
            put16(&mut out, 20);
            put16(&mut out, 0x0800);
            put16(&mut out, entry.method);
            put16(&mut out, 0);
            put16(&mut out, 0x21);
            put32(&mut out, entry.crc);
            put32(&mut out, entry.data.len() as u32);
            put32(&mut out, entry.size);
            put16(&mut out, name.len() as u16);
            put16(&mut out, 0);
            put16(&mut out, 0);
            put16(&mut out, 0);
            put16(&mut out, 0);
            put32(&mut out, 0);
            put32(&mut out, entry.offset);
            out.extend_from_slice(name);
        }
        let size = out.len() as u32 - directory;
        put32(&mut out, 0x0605_4B50);
        put16(&mut out, 0);
        put16(&mut out, 0);
        put16(&mut out, self.entries.len() as u16);
        put16(&mut out, self.entries.len() as u16);
        put32(&mut out, size);
        put32(&mut out, directory);
        put16(&mut out, 0);
        out
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// 读出 ZIP 里的全部条目：路径（正斜杠）→ 内容。
pub fn read(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    const SIGNATURE: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
    let tail = bytes.len().saturating_sub(22);
    let start = bytes.len().saturating_sub(65_557);
    let end = (start..=tail)
        .rev()
        .find(|&at| bytes.get(at..at + 4) == Some(&SIGNATURE[..]))
        .ok_or(tr!("不是 ZIP 文件（找不到中央目录）"))?;
    let bad = || tr!("ZIP 的中央目录损坏").to_string();
    let (count, mut at) = (u16_at(bytes, end + 10).ok_or_else(bad)? as usize, u32_at(bytes, end + 16).ok_or_else(bad)? as usize);
    let mut files = HashMap::new();
    for _ in 0..count {
        const CENTRAL: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];
        if bytes.get(at..at + 4) != Some(&CENTRAL[..]) {
            return Err(tr!("ZIP 的中央目录损坏").into());
        }
        let flags = u16_at(bytes, at + 8).ok_or_else(bad)?;
        if flags & 1 != 0 {
            return Err(tr!("ZIP 条目加了密，读不了").into());
        }
        let (method, packed) = (u16_at(bytes, at + 10).ok_or_else(bad)?, u32_at(bytes, at + 20).ok_or_else(bad)? as usize);
        let (name_len, extra_len, comment_len) = (u16_at(bytes, at + 28).ok_or_else(bad)? as usize, u16_at(bytes, at + 30).ok_or_else(bad)? as usize, u16_at(bytes, at + 32).ok_or_else(bad)? as usize);
        let local = u32_at(bytes, at + 42).ok_or_else(bad)? as usize;
        let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len).ok_or(tr!("ZIP 的中央目录损坏"))?)
            .replace('\\', "/");
        at += 46 + name_len + extra_len + comment_len;
        const LOCAL: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
        if bytes.get(local..local + 4) != Some(&LOCAL[..]) {
            return Err(tr!("ZIP 的文件头损坏").into());
        }
        let (local_name, local_extra) = (u16_at(bytes, local + 26).ok_or_else(bad)? as usize, u16_at(bytes, local + 28).ok_or_else(bad)? as usize);
        let from = local + 30 + local_name + local_extra;
        let data = bytes.get(from..from + packed).ok_or(tr!("ZIP 的条目数据不完整"))?;
        let content = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, 512 * 1024 * 1024)
                .map_err(|err| tr!("ZIP 条目解压失败：{}", err))?,
            _ => return Err(tr!("ZIP 条目用了不支持的压缩方式（{}）", method)),
        };
        files.insert(name, content);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back_a_zip() {
        let mut writer = Writer::new();
        writer.push("[Content_Types].xml", b"<?xml version=\"1.0\"?><Types/>".to_vec(), true);
        let random: Vec<u8> = (0..4096u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        writer.push("word/media/image1.png", random.clone(), false);
        writer.push("empty.txt", Vec::new(), true);
        let bytes = writer.finish();
        let files = read(&bytes).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files["[Content_Types].xml"], b"<?xml version=\"1.0\"?><Types/>");
        assert_eq!(files["word/media/image1.png"], random);
        assert!(files["empty.txt"].is_empty());
        assert!(bytes.starts_with(b"PK\x03\x04"));
    }

    #[test]
    fn rejects_non_zip_input() {
        assert!(read(b"not a zip at all, really").is_err());
        assert!(read(b"").is_err());
    }
}
