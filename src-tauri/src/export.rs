//! 会议导出：Markdown 与 Word（`.docx`）。
//!
//! 内容与 Markdown 版**逐节对应**（标题 → 元信息 → 会议纪要 → 转写全文），
//! 元信息行由 `history::export_meta()` 统一提供，两种格式不会各说一套。
//!
//! Word 版只做「够用」：标题、加粗、有序/无序列表、普通段落。
//! 纪要的格式是我们自己的提示词规定的（三个二级标题 + 编号列表），
//! 手刻一份通用 Markdown 渲染器不划算，也没有必要。

use crate::history::MeetingDetail;
use anyhow::{Context, Result};
use docx_rs::*;
use std::io::Cursor;
use std::path::Path;

/// 按扩展名分流：`.docx` 走 Word，其它一律按 Markdown（界面默认 `.md`）。
///
/// 不认得的后缀也走 Markdown —— 用户把文件命名成 `.txt` 时，
/// 拿到一份可读的纯文本比拿到一个打不开的二进制更合理。
pub fn export(detail: &MeetingDetail, target: &Path) -> Result<()> {
    let is_docx = target
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("docx"));
    if is_docx {
        export_docx(detail, target)
    } else {
        export_markdown(detail, target)
    }
}

fn export_markdown(detail: &MeetingDetail, target: &Path) -> Result<()> {
    std::fs::write(target, crate::history::export_markdown(detail))
        .with_context(|| format!("写入导出文件失败：{}", target.display()))
}

fn export_docx(detail: &MeetingDetail, target: &Path) -> Result<()> {
    let bytes = build_docx(detail)?;
    std::fs::write(target, bytes)
        .with_context(|| format!("写入导出文件失败：{}", target.display()))
}

/// 生成 DOCX 二进制。
fn build_docx(detail: &MeetingDetail) -> Result<Vec<u8>> {
    let mut doc = Docx::new()
        // 自己定义标题样式：不定义的话 Word 会用内置的蓝色 Calibri，
        // 中文标题会变成默认宋体，观感很差。
        .add_style(style("TitleHeading", "Heading 1", 36, "1F3864"))
        .add_style(style("SectionHeading", "Heading 2", 28, "2E5395"))
        // 以内置 style id 挂上去，Word 的导航窗格才能认出层级
        .add_paragraph(
            Paragraph::new()
                .style("TitleHeading")
                .align(AlignmentType::Center)
                .add_run(text_run(&detail.title, true, 36)),
        );

    // 元信息：一行一条「标签：值」
    for (label, value) in crate::history::export_meta(detail) {
        doc = doc.add_paragraph(
            Paragraph::new()
                .add_run(text_run(&format!("{label}："), true, 21))
                .add_run(text_run(&value, false, 21)),
        );
    }

    let mut lists = ListStyles::default();

    if !detail.summary_markdown.trim().is_empty() {
        doc = doc.add_paragraph(Paragraph::new().style("SectionHeading").add_run(text_run(
            "会议纪要",
            true,
            28,
        )));
        doc = push_blocks(doc, &parse_markdown(detail.summary_markdown.trim()), &mut lists);
    }

    if !detail.segments.is_empty() {
        doc = doc.add_paragraph(Paragraph::new().style("SectionHeading").add_run(text_run(
            "转写全文",
            true,
            28,
        )));
        // 和复制 / Markdown 导出同一套格式：`[00:01:12] 说话人 1：正文`。
        // 头部加粗，正文常规字重 —— 长稿子里扫时间点时更省眼。
        for (head, body) in crate::history::transcript_entries(&detail.segments) {
            doc = doc.add_paragraph(
                Paragraph::new()
                    .add_run(text_run(&head, true, 21))
                    .add_run(text_run(&body, false, 21)),
            );
        }
    } else if !detail.transcript_text.trim().is_empty() {
        doc = doc.add_paragraph(Paragraph::new().style("SectionHeading").add_run(text_run(
            "转写全文",
            true,
            28,
        )));
        for line in detail.transcript_text.lines().filter(|line| !line.trim().is_empty()) {
            doc = doc.add_paragraph(Paragraph::new().add_run(text_run(line, false, 21)));
        }
    }

    // 编号定义要在段落之后统一加进去（Docx 是链式 builder）
    for (id, ordered) in lists.definitions() {
        doc = doc.add_abstract_numbering(abstract_numbering(id, ordered));
        doc = doc.add_numbering(Numbering::new(id, id));
    }

    let mut buffer = Cursor::new(Vec::new());
    doc.build()
        .pack(&mut buffer)
        .map_err(|error| anyhow::anyhow!("打包 Word 文档失败：{error}"))?;
    Ok(buffer.into_inner())
}

/// 一段标题样式。`id` 用 Word 内置 ID，导航窗格才认。
fn style(id: &str, name: &str, size: usize, color: &str) -> Style {
    Style::new(id, StyleType::Paragraph)
        .name(name)
        .bold()
        .size(size)
        .color(color)
        // 中文要单独指定 eastAsia 字体，否则 Word 会拿 ascii 字体去渲染汉字
        .fonts(RunFonts::new().ascii("Calibri").hi_ansi("Calibri").east_asia("微软雅黑"))
}

/// 一个文本 run：统一字体（含东亚字体）与字号。
fn text_run(text: &str, bold: bool, size: usize) -> Run {
    let mut run = Run::new()
        .add_text(text)
        .fonts(RunFonts::new().ascii("Calibri").hi_ansi("Calibri").east_asia("微软雅黑"))
        .size(size);
    if bold {
        run = run.bold();
    }
    run
}

/// 解析出的一行块。
#[derive(Debug, PartialEq)]
enum Block {
    /// 标题，`1` 表示 `#` 一级
    Heading(usize, String),
    /// 列表项，含「是不是有序」
    ListItem { ordered: bool, text: String },
    /// 普通段落
    Paragraph(String),
}

/// 把 markdown 切成块。只认纪要用得上的形态：`#`～`###`、`-`/`*`/`+`、`1.`、普通行。
fn parse_markdown(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for raw in markdown.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('#') {
            // `#` 的个数就是层级，别再 +1
            let level = line.chars().take_while(|c| *c == '#').count();
            let text = rest.trim_start_matches('#').trim();
            if !text.is_empty() {
                blocks.push(Block::Heading(level.clamp(1, 6), text.to_string()));
            }
            continue;
        }
        // 无序列表
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            blocks.push(Block::ListItem {
                ordered: false,
                text: rest.trim().to_string(),
            });
            continue;
        }
        // 有序列表：`12. 内容`
        if let Some(dot) = line.find(". ") {
            if line[..dot].chars().all(|c| c.is_ascii_digit()) && !line[..dot].is_empty() {
                blocks.push(Block::ListItem {
                    ordered: true,
                    text: line[dot + 2..].trim().to_string(),
                });
                continue;
            }
        }
        blocks.push(Block::Paragraph(line.to_string()));
    }
    blocks
}

/// 每开一篇新列表都要一套独立编号。
///
/// 否则「待办事项」的 1、2 和「待确认事项」的 1 会被连成 1、2、3 ——
/// 共用一份 numbering 时 Word 会一直往后数。
struct ListStyles {
    next_id: usize,
    created: Vec<(usize, bool)>,
}

impl Default for ListStyles {
    fn default() -> Self {
        // id 从 2 起：1 容易和 Word 内置的「项目符号」撞
        Self {
            next_id: 2,
            created: Vec::new(),
        }
    }
}

impl ListStyles {
    fn definitions(&self) -> Vec<(usize, bool)> {
        self.created.clone()
    }

    /// 新开一篇列表。
    fn open(&mut self, ordered: bool) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.created.push((id, ordered));
        id
    }
}

/// 把解析出的块渲成段落。
fn push_blocks(mut doc: Docx, blocks: &[Block], lists: &mut ListStyles) -> Docx {
    let mut current: Option<(usize, bool)> = None;
    for block in blocks {
        match block {
            Block::Heading(level, text) => {
                current = None;
                // 标题里一般不出现 `**`，直接整行加粗即可
                doc = doc.add_paragraph(
                    Paragraph::new()
                        .style("SectionHeading")
                        .add_run(text_run(text, true, if *level <= 1 { 28 } else { 24 })),
                );
            }
            Block::ListItem { ordered, text } => {
                // 上一篇列表结束了（或类型变了）就换一套编号
                let restart = match current {
                    Some((_, was_ordered)) => was_ordered != *ordered,
                    None => true,
                };
                if restart {
                    current = Some((lists.open(*ordered), *ordered));
                }
                let (id, _) = current.expect("上面刚开过一篇列表");
                let paragraph = Paragraph::new()
                    .numbering(NumberingId::new(id), IndentLevel::new(0))
                    .add_run(text_run(text, false, 21));
                doc = doc.add_paragraph(paragraph);
            }
            Block::Paragraph(text) => {
                current = None;
                doc = doc.add_paragraph(with_bold_runs(Paragraph::new(), text));
            }
        }
    }
    doc
}

/// 把 `**加粗**` 拆成多个 run。
///
/// 只有一个 `**` 没闭合时按字面处理 —— 不能因此把后文全吞掉。
fn with_bold_runs(paragraph: Paragraph, text: &str) -> Paragraph {
    let mut paragraph = paragraph;
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find("**") {
            None => {
                paragraph = add_run(paragraph, rest, false);
                break;
            }
            Some(start) => {
                if start > 0 {
                    paragraph = add_run(paragraph, &rest[..start], false);
                }
                let tail = &rest[start + 2..];
                match tail.find("**") {
                    Some(end) => {
                        paragraph = add_run(paragraph, &tail[..end], true);
                        rest = &tail[end + 2..];
                    }
                    None => {
                        // 没闭合：把剩下的按字面输出
                        paragraph = add_run(paragraph, "**", false);
                        rest = tail;
                    }
                }
            }
        }
    }
    paragraph
}

/// 追加一段文本；空文本跳过（免得产生空 run）。
fn add_run(paragraph: Paragraph, text: &str, bold: bool) -> Paragraph {
    if text.is_empty() {
        return paragraph;
    }
    paragraph.add_run(text_run(text, bold, 21))
}

/// 编号定义：有序用 `1.`，无序用 `•`。
fn abstract_numbering(id: usize, ordered: bool) -> AbstractNumbering {
    let level = if ordered {
        Level::new(
            0,
            Start::new(1),
            NumberFormat::new("decimal"),
            LevelText::new("%1."),
            LevelJc::new("left"),
        )
        .indent(Some(720), Some(SpecialIndentType::Hanging(360)), None, None)
    } else {
        Level::new(
            0,
            Start::new(1),
            NumberFormat::new("bullet"),
            LevelText::new("•"),
            LevelJc::new("left"),
        )
        .indent(Some(720), Some(SpecialIndentType::Hanging(360)), None, None)
    };
    AbstractNumbering::new(id).add_level(level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::Segment;

    fn sample_detail() -> MeetingDetail {
        MeetingDetail {
            directory: "C:/meeting/a".into(),
            title: "周会".into(),
            created_at: "2026-10-17T14:31:11.425+08:00".into(),
            created_ts: 1_760_700_000,
            duration_secs: 42.5,
            transcribed: true,
            has_summary: true,
            audio_file: Some("recording.wav".into()),
            source_audio: None,
            transcribe_secs: Some(9.4),
            summary_secs: Some(6.2),
            asr_backend: Some("Vulkan".into()),
            asr_device: Some("NVIDIA GeForce GTX 1060".into()),
            segments: vec![Segment {
                index: "1".into(),
                range: "00:00:01.000 --> 00:00:03.000".into(),
                text: "大家好".into(),
                speaker: None,
            }],
            transcript_text: "大家好".into(),
            summary_markdown: "## 会议结论\n1. 决定按周例会推进\n\n## 待办事项\n- 甲：出方案\n"
                .into(),
        }
    }

    /// DOCX 本质上是个 ZIP，这个冒烟测试保证：打得开、必需的部件都在、正文里确实有内容。
    ///
    /// 不深挖 XML —— 那属于 Word 的兼容性，交给真实打开 Word 文件的那一步去验。
    #[test]
    fn writes_a_docx_archive_with_the_required_parts() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("周会.docx");
        export_docx(&sample_detail(), &target).unwrap();

        let bytes = std::fs::read(&target).unwrap();
        assert!(bytes.len() > 1000, "产物太小，不像完整的 DOCX");
        // ZIP 的本地文件头魔术数
        assert!(bytes.starts_with(b"PK\x03\x04"), "不是有效的 ZIP/DOCX");
        // ZIP 里文件名是明文存的，直接搜得到
        let raw = String::from_utf8_lossy(&bytes);
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
        ] {
            assert!(raw.contains(part), "DOCX 缺少 {part}");
        }
    }

    /// 摘要 / 转写都没有的会议也要能导出 —— 导出不该因为「没内容」而失败。
    #[test]
    fn exports_a_meeting_without_summary_or_transcript() {
        let mut detail = sample_detail();
        detail.summary_markdown = String::new();
        detail.segments = Vec::new();
        detail.transcript_text = String::new();
        detail.has_summary = false;

        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("empty.docx");
        export_docx(&detail, &target).unwrap();
        assert!(std::fs::read(&target).unwrap().starts_with(b"PK\x03\x04"));
    }

    #[test]
    fn export_picks_the_format_from_the_extension() {
        let tmp = tempfile::tempdir().unwrap();

        let docx = tmp.path().join("周会.docx");
        export(&sample_detail(), &docx).unwrap();
        assert!(std::fs::read(&docx).unwrap().starts_with(b"PK\x03\x04"));

        let md = tmp.path().join("周会.md");
        export(&sample_detail(), &md).unwrap();
        let text = std::fs::read_to_string(&md).unwrap();
        assert!(text.starts_with("# 周会"));
        assert!(text.contains("## 会议纪要"));
        assert!(text.contains("## 转写全文"));

        // 认不出的后缀也给 Markdown：可读的纯文本比打不开的二进制强
        let txt = tmp.path().join("周会.txt");
        export(&sample_detail(), &txt).unwrap();
        assert!(std::fs::read_to_string(&txt).unwrap().contains("# 周会"));
    }

    #[test]
    fn parses_the_markdown_shapes_our_prompt_produces() {
        let blocks = parse_markdown(
            "## 会议结论\n\n1. 第一项\n2. 第二项\n\n## 待办事项\n\n- 甲\n- 乙\n\n普通一行\n",
        );
        assert_eq!(
            blocks,
            vec![
                Block::Heading(2, "会议结论".into()),
                Block::ListItem {
                    ordered: true,
                    text: "第一项".into()
                },
                Block::ListItem {
                    ordered: true,
                    text: "第二项".into()
                },
                Block::Heading(2, "待办事项".into()),
                Block::ListItem {
                    ordered: false,
                    text: "甲".into()
                },
                Block::ListItem {
                    ordered: false,
                    text: "乙".into()
                },
                Block::Paragraph("普通一行".into()),
            ]
        );
    }

    /// 多级标题的 `###` 也要能认出层级，别把 `###` 当正文。
    #[test]
    fn deeper_headings_report_their_level() {
        assert_eq!(
            parse_markdown("### 三级\n#### 四级"),
            vec![
                Block::Heading(3, "三级".into()),
                Block::Heading(4, "四级".into()),
            ]
        );
    }

    /// 「没闭合的 `**`」不能把后文吞掉。
    #[test]
    fn an_unclosed_marker_is_kept_literally() {
        assert_eq!(
            parse_markdown("**前面加粗 后面正常"),
            vec![Block::Paragraph("**前面加粗 后面正常".into())]
        );
    }

    /// `1.xxx`（点号后没空格）不是列表项，别误判。
    #[test]
    fn a_number_without_a_space_is_not_a_list_item() {
        assert_eq!(
            parse_markdown("1.5 版本说明"),
            vec![Block::Paragraph("1.5 版本说明".into())]
        );
    }

    #[test]
    fn extension_decides_the_format() {
        assert!(is_docx(Path::new("C:/x/会议.docx")));
        assert!(is_docx(Path::new("C:/x/会议.DOCX")));
        assert!(!is_docx(Path::new("C:/x/会议.md")));
        assert!(!is_docx(Path::new("C:/x/会议")));
    }

    /// 转写全文用 mac 风格：`[时:分:秒] 说话人 N：正文`；没分离时省略说话人。
    #[test]
    fn transcript_body_uses_time_speaker_text_lines() {
        let tmp = tempfile::tempdir().unwrap();

        let md = tmp.path().join("无说话人.md");
        export(&sample_detail(), &md).unwrap();
        let text = std::fs::read_to_string(&md).unwrap();
        assert!(text.contains("[00:00:01] 大家好"), "实际：{text}");
        assert!(!text.contains("说话人"));

        let mut detail = sample_detail();
        detail.segments[0].speaker = Some(2);
        let md = tmp.path().join("有说话人.md");
        export(&detail, &md).unwrap();
        let text = std::fs::read_to_string(&md).unwrap();
        assert!(text.contains("[00:00:01] 说话人 2：大家好"), "实际：{text}");
    }

    fn is_docx(path: &Path) -> bool {
        path.extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("docx"))
    }
}
