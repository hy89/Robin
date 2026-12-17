//! 参考文档读取：给纪要生成提供会议主题 / 术语背景。
//!
//! 只做快速、本地的正文提取（纯文本 + .docx），不调用任何大模型或 OCR：
//! - 纯文本类（.md / .txt / .csv / .json / .html ...）：自动识别 UTF-8 / UTF-16 / GB18030
//! - Word（.docx）：解 ZIP 读 `word/document.xml`，按段落拼出正文
//! - 旧版 .doc 是二进制复合文档，明确报错让对方另存为 .docx
//!
//! 所有文档合计截断到 `MAX_TOTAL_CHARS`，避免把模型上下文撑爆。

use anyhow::{bail, Context, Result};
use std::io::{Cursor, Read};
use std::path::Path;

/// 发给大模型的参考文档正文总字符上限。
pub const MAX_TOTAL_CHARS: usize = 12_000;
/// 单个文档读盘的大小上限，防止误选大文件把内存吃光。
const MAX_DOC_BYTES: u64 = 20 * 1024 * 1024;

/// 读取一组参考文档 + 直接粘贴的文字，拼成可直接放进提示词的文本块。
/// 全部为空 / 读不出正文时返回 None（调用方决定是否当作错误）。
pub fn load(paths: &[String], notes: &[String]) -> Result<Option<String>> {
    let mut items: Vec<(String, String)> = Vec::new();
    for raw in paths {
        let path = Path::new(raw);
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| raw.clone());
        let text = read_document(path)
            .with_context(|| format!("读取参考文档失败：{}", path.display()))?;
        let text = text.trim();
        if !text.is_empty() {
            items.push((format!("【文档：{name}】"), text.to_string()));
        }
    }
    for (index, note) in notes.iter().enumerate() {
        let text = note.trim();
        if !text.is_empty() {
            items.push((format!("【粘贴内容 {}】", index + 1), text.to_string()));
        }
    }

    let mut blocks: Vec<String> = Vec::new();
    let mut remaining = MAX_TOTAL_CHARS;
    for (label, text) in items {
        if remaining == 0 {
            break;
        }
        let total_chars = text.chars().count();
        let piece: String = if total_chars > remaining {
            let mut cut: String = text.chars().take(remaining).collect();
            cut.push_str("
…（已截断）");
            cut
        } else {
            text
        };
        remaining = remaining.saturating_sub(total_chars);
        blocks.push(format!("{label}
{piece}"));
    }

    if blocks.is_empty() {
        Ok(None)
    } else {
        Ok(Some(blocks.join("

")))
    }
}

/// 读取单个文档的纯文本正文。
pub fn read_document(path: &Path) -> Result<String> {
    let meta = std::fs::metadata(path).with_context(|| "无法访问文件")?;
    if !meta.is_file() {
        bail!("不是文件");
    }
    if meta.len() > MAX_DOC_BYTES {
        bail!("文件过大（超过 20 MB），请只提供需要的正文部分");
    }
    let bytes = std::fs::read(path).with_context(|| "读取文件失败")?;
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "docx" => docx_text(&bytes),
        "doc" => bail!("暂不支持旧版 .doc 格式，请用 Word 另存为 .docx 后再试"),
        "html" | "htm" => {
            let text = strip_markup(&decode_text(&bytes));
            if text.trim().is_empty() {
                bail!("文档里没有可读文字");
            }
            Ok(text)
        }
        "txt" | "md" | "markdown" | "csv" | "tsv" | "json" | "log" | "yaml" | "yml"
        | "toml" | "ini" | "xml" => plain_text(&decode_text(&bytes)),
        _ => {
            // 未知扩展名：看起来像文本就按文本读，二进制直接拒绝。
            let text = decode_text(&bytes);
            if looks_binary(&bytes, &text) {
                bail!("不支持的格式（支持 .md / .txt / .docx 等文本类文件）");
            }
            plain_text(&text)
        }
    }
}

fn plain_text(text: &str) -> Result<String> {
    let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
    if cleaned.trim().is_empty() {
        bail!("文档里没有可读文字");
    }
    Ok(cleaned)
}

/// 解码文本字节：BOM 优先，其次 UTF-8，最后按中文环境常见的 GB18030 兜底。
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16(&bytes[2..], true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16(&bytes[2..], false);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => {
            let (decoded, _, _) = encoding_rs::GB18030.decode(bytes);
            decoded.into_owned()
        }
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| {
            if little_endian {
                u16::from_le_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], chunk[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn looks_binary(bytes: &[u8], text: &str) -> bool {
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return true;
    }
    let sample: Vec<char> = text.chars().take(4096).collect();
    if sample.is_empty() {
        return false;
    }
    let control = sample
        .iter()
        .filter(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t' | '\u{0c}'))
        .count();
    control * 20 > sample.len()
}

/// 剥离 HTML / 简单标记的标签，只保留正文文字。
fn strip_markup(text: &str) -> String {
    let mut out = String::new();
    let mut cursor = 0usize;
    let bytes = text.as_bytes();
    while cursor < bytes.len() {
        let rest = &text[cursor..];
        let Some(open) = rest.find('<') else {
            out.push_str(&decode_xml_entities(rest));
            break;
        };
        if open > 0 {
            out.push_str(&decode_xml_entities(&rest[..open]));
        }
        let after_open = cursor + open;
        let Some(close) = text[after_open..].find('>') else {
            break;
        };
        let tag = &text[after_open + 1..after_open + close];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if closing && matches!(name.as_str(), "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4")
            || name == "br"
        {
            out.push('\n');
        } else if !closing {
            out.push(' ');
        }
        cursor = after_open + close + 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 从 .docx 的 ZIP 包里读 `word/document.xml` 并提取正文。
fn docx_text(bytes: &[u8]) -> Result<String> {
    let cursor = Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("不是有效的 .docx 文件")?;
    let mut xml_bytes = Vec::new();
    {
        let mut file = archive
            .by_name("word/document.xml")
            .context("文档里缺少正文（word/document.xml）")?;
        file.read_to_end(&mut xml_bytes)
            .context("读取 .docx 正文失败")?;
    }
    let xml = decode_text(&xml_bytes);
    let text = extract_docx_text(&xml);
    if text.trim().is_empty() {
        bail!("文档里没有可读文字");
    }
    Ok(text)
}

/// 从 WordprocessingML 里提取 `<w:t>` 文本，段落 / 换行 / 制表符转成空白。
fn extract_docx_text(xml: &str) -> String {
    let bytes = xml.as_bytes();
    let mut out = String::new();
    let mut cursor = 0usize;
    let mut in_text = false;

    while cursor < bytes.len() {
        if bytes[cursor] == b'<' {
            let Some(rel_close) = xml[cursor..].find('>') else {
                break;
            };
            let tag = &xml[cursor + 1..cursor + rel_close];
            let closing = tag.starts_with('/');
            let body = tag.trim_start_matches('/');
            let self_closing = body.ends_with('/');
            let name = body
                .split(|ch: char| ch.is_whitespace() || ch == '/')
                .next()
                .unwrap_or("");
            match name {
                "w:t" if !closing && !self_closing => in_text = true,
                "w:t" if closing => in_text = false,
                "w:p" if closing => out.push('\n'),
                "w:br" | "w:cr" => out.push('\n'),
                "w:tab" => out.push('\t'),
                _ => {}
            }
            cursor += rel_close + 1;
        } else {
            let end = xml[cursor..]
                .find('<')
                .map(|offset| cursor + offset)
                .unwrap_or(bytes.len());
            if in_text {
                out.push_str(&decode_xml_entities(&xml[cursor..end]));
            }
            cursor = end;
        }
    }

    out.replace("\r\n", "\n")
        .split('\n')
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 解 XML / HTML 常见实体。
fn decode_xml_entities(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        if semi > 12 {
            out.push_str("&");
            rest = &after[1..];
            continue;
        }
        let entity = &after[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_markdown_as_utf8() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("主题.md");
        std::fs::write(&path, "# 周会主题\n讨论知更鸟项目").unwrap();
        let text = read_document(&path).unwrap();
        assert!(text.contains("知更鸟项目"));
    }

    #[test]
    fn falls_back_to_gb18030_for_chinese_text_files() {
        let (encoded, _, _) = encoding_rs::GB18030.encode("扁鹊项目上线");
        let decoded = decode_text(&encoded);
        assert_eq!(decoded, "扁鹊项目上线");
    }

    #[test]
    fn decodes_utf16_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "会议".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes), "会议");
    }

    #[test]
    fn extracts_paragraph_text_from_document_xml() {
        let xml = r#"<?xml version="1.0"?><w:document><w:body>
            <w:p><w:r><w:t>会议主题：</w:t></w:r><w:r><w:t>知更鸟 &amp; Robin</w:t></w:r></w:p>
            <w:p><w:r><w:t>参会人：张三</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let text = extract_docx_text(xml);
        assert!(text.contains("会议主题：知更鸟 & Robin"), "实际：{text}");
        assert!(text.contains("参会人：张三"));
    }

    #[test]
    fn reads_a_real_docx_archive() {
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>项目背景</w:t></w:r></w:p></w:body></w:document>"#;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("word/document.xml", options).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        let bytes = zip.finish().unwrap().into_inner();

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("资料.docx");
        std::fs::write(&path, bytes).unwrap();
        assert!(read_document(&path).unwrap().contains("项目背景"));
    }

    #[test]
    fn old_doc_gets_a_clear_error() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("旧文档.doc");
        std::fs::write(&path, b"\xD0\xCF\x11\xE0").unwrap();
        let error = read_document(&path).unwrap_err().to_string();
        assert!(error.contains("docx"), "实际：{error}");
    }

    #[test]
    fn truncates_long_documents_without_pushing_past_the_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, "甲".repeat(MAX_TOTAL_CHARS + 100)).unwrap();
        std::fs::write(&b, "乙乙乙").unwrap();
        let block = load(
            &[a.display().to_string(), b.display().to_string()],
            &[],
        )
        .unwrap()
        .unwrap();
        assert!(block.contains("【文档：a.txt】"));
        assert!(block.contains("已截断"));
        assert!(!block.contains("乙乙乙"));
        assert!(block.chars().count() <= MAX_TOTAL_CHARS + 100);
    }

    #[test]
    fn pasted_notes_are_included_with_their_own_labels() {
        let block = load(&[], &["本周讨论：知更鸟 0.4 发布".to_string(), "  ".to_string()])
            .unwrap()
            .unwrap();
        assert!(block.contains("【粘贴内容 1】"));
        assert!(block.contains("本周讨论：知更鸟 0.4 发布"));
        assert!(!block.contains("【粘贴内容 2】"));
    }

    #[test]
    fn binary_unknown_file_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("blob.bin");
        std::fs::write(&path, [0u8, 1, 2, 3, 0, 255, 254]).unwrap();
        assert!(read_document(&path).is_err());
    }
}
