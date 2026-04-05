use crate::db::DbState;
use chrono::{DateTime, Local};
use rust_xlsxwriter::{Color, Format, Workbook, XlsxError};
use tauri::State;

#[tauri::command]
pub async fn pick_export_dir() -> Result<Option<String>, String> {
    let dir = rfd::FileDialog::new()
        .set_title("选择导出目录")
        .pick_folder();
    Ok(dir.map(|p| p.to_string_lossy().to_string()))
}

#[derive(Debug)]
struct ExportTask {
    file_name: String,
    status: String,
    violation_cnt: i64,
    finished_at: Option<String>,
    model: Option<String>,
    backend: Option<String>,
    created_at: String,
}

#[derive(Debug)]
struct ExportViolation {
    file_name: String,
    word: String,
    severity: Option<i64>,
    context: String,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
}

#[derive(Debug)]
struct ExportTranscript {
    file_name: String,
    text: String,
}

#[tauri::command]
pub async fn export_excel(
    db_state: State<'_, DbState>,
    task_ids: Vec<String>,
    output_dir: String,
) -> Result<String, String> {
    let (tasks, violations, transcripts) = {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        let tasks = query_tasks(&conn, &task_ids).map_err(|e| e.to_string())?;
        let violations = query_violations(&conn, &task_ids).map_err(|e| e.to_string())?;
        let transcripts = query_transcripts(&conn, &task_ids).map_err(|e| e.to_string())?;
        (tasks, violations, transcripts)
    };

    let dir = if output_dir.trim().is_empty() {
        let user = std::env::var("USERPROFILE")
            .map_err(|e| format!("EXPORT_FAILED: USERPROFILE missing: {}", e))?;
        std::path::PathBuf::from(user).join("Desktop")
    } else {
        std::path::PathBuf::from(output_dir)
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("EXPORT_FAILED: {}", e))?;
    let file_name = format!("违规检测结果_{}.xlsx", Local::now().format("%Y%m%d_%H%M%S"));
    let output = dir.join(file_name);

    write_workbook(&output, &tasks, &violations, &transcripts)
        .map_err(|e| format!("EXPORT_FAILED: {}", e))?;
    Ok(output.display().to_string())
}

fn query_tasks(conn: &rusqlite::Connection, task_ids: &[String]) -> anyhow::Result<Vec<ExportTask>> {
    let mut rows_out = Vec::new();
    if task_ids.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT file_name, status, violation_cnt, finished_at, model, backend, created_at
             FROM tasks
             WHERE status = 'succeeded'
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExportTask {
                file_name: r.get(0)?,
                status: r.get(1)?,
                violation_cnt: r.get(2)?,
                finished_at: r.get(3)?,
                model: r.get(4)?,
                backend: r.get(5)?,
                created_at: r.get(6)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    } else {
        let placeholders = std::iter::repeat("?")
            .take(task_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT file_name, status, violation_cnt, finished_at, model, backend, created_at
             FROM tasks WHERE id IN ({}) ORDER BY created_at ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(task_ids.iter()), |r| {
            Ok(ExportTask {
                file_name: r.get(0)?,
                status: r.get(1)?,
                violation_cnt: r.get(2)?,
                finished_at: r.get(3)?,
                model: r.get(4)?,
                backend: r.get(5)?,
                created_at: r.get(6)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    }
    Ok(rows_out)
}

fn query_violations(
    conn: &rusqlite::Connection,
    task_ids: &[String],
) -> anyhow::Result<Vec<ExportViolation>> {
    let mut rows_out = Vec::new();
    if task_ids.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT t.file_name, v.word, v.severity, v.context, v.start_ms, v.end_ms
             FROM violations v
             JOIN tasks t ON t.id = v.task_id
             WHERE t.status = 'succeeded'
             ORDER BY v.id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExportViolation {
                file_name: r.get(0)?,
                word: r.get(1)?,
                severity: r.get(2)?,
                context: r.get(3)?,
                start_ms: r.get(4)?,
                end_ms: r.get(5)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    } else {
        let placeholders = std::iter::repeat("?")
            .take(task_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT t.file_name, v.word, v.severity, v.context, v.start_ms, v.end_ms
             FROM violations v
             JOIN tasks t ON t.id = v.task_id
             WHERE t.id IN ({})
             ORDER BY v.id ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(task_ids.iter()), |r| {
            Ok(ExportViolation {
                file_name: r.get(0)?,
                word: r.get(1)?,
                severity: r.get(2)?,
                context: r.get(3)?,
                start_ms: r.get(4)?,
                end_ms: r.get(5)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    }
    Ok(rows_out)
}

fn query_transcripts(
    conn: &rusqlite::Connection,
    task_ids: &[String],
) -> anyhow::Result<Vec<ExportTranscript>> {
    let mut rows_out = Vec::new();
    if task_ids.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT t.file_name, tr.text
             FROM transcripts tr
             JOIN tasks t ON t.id = tr.task_id
             WHERE t.status = 'succeeded'
             ORDER BY t.created_at ASC, tr.seg_index ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExportTranscript {
                file_name: r.get(0)?,
                text: r.get(1)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    } else {
        let placeholders = std::iter::repeat("?")
            .take(task_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT t.file_name, tr.text
             FROM transcripts tr
             JOIN tasks t ON t.id = tr.task_id
             WHERE t.id IN ({})
             ORDER BY t.created_at ASC, tr.seg_index ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(task_ids.iter()), |r| {
            Ok(ExportTranscript {
                file_name: r.get(0)?,
                text: r.get(1)?,
            })
        })?;
        for row in rows {
            rows_out.push(row?);
        }
    }
    Ok(rows_out)
}

fn write_workbook(
    output: &std::path::Path,
    tasks: &[ExportTask],
    violations: &[ExportViolation],
    transcripts: &[ExportTranscript],
) -> Result<(), XlsxError> {
    let mut workbook = Workbook::new();
    let keyword_format = Format::new().set_bold().set_font_color(Color::Red);
    let keyword_format_high = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0xB91C1C));
    let keyword_format_medium = Format::new()
        .set_bold()
        .set_font_color(Color::RGB(0xB45309))
        .set_background_color(Color::RGB(0xFEF3C7));
    let severity_format_high = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0x7F1D1D));
    let severity_format_medium = Format::new()
        .set_bold()
        .set_font_color(Color::RGB(0x92400E))
        .set_background_color(Color::RGB(0xFDE68A));
    let wrap_format = Format::new().set_text_wrap();

    let summary = workbook.add_worksheet();
    summary.set_name("汇总")?;
    summary.write_string(0, 0, "序号")?;
    summary.write_string(0, 1, "文件名")?;
    summary.write_string(0, 2, "状态")?;
    summary.write_string(0, 3, "违规词数")?;
    summary.write_string(0, 4, "检测时间")?;
    summary.write_string(0, 5, "使用模型")?;
    summary.write_string(0, 6, "后端")?;
    summary.write_string(0, 7, "耗时(秒)")?;

    for (idx, t) in tasks.iter().enumerate() {
        let row = (idx + 1) as u32;
        summary.write_number(row, 0, (idx + 1) as f64)?;
        summary.write_string(row, 1, &sanitize_excel_text(&t.file_name))?;
        summary.write_string(row, 2, &sanitize_excel_text(&t.status))?;
        summary.write_number(row, 3, t.violation_cnt as f64)?;
        summary.write_string(
            row,
            4,
            &sanitize_excel_text(t.finished_at.as_deref().unwrap_or("-")),
        )?;
        summary.write_string(row, 5, &sanitize_excel_text(t.model.as_deref().unwrap_or("-")))?;
        summary.write_string(row, 6, &sanitize_excel_text(t.backend.as_deref().unwrap_or("-")))?;
        let elapsed = compute_elapsed_sec(&t.created_at, t.finished_at.as_deref());
        summary.write_string(row, 7, &elapsed)?;
    }

    let detail = workbook.add_worksheet();
    detail.set_name("违规内容")?;
    detail.write_string(0, 0, "文件名")?;
    detail.write_string(0, 1, "时间")?;
    detail.write_string(0, 2, "严重等级")?;
    detail.write_string(0, 3, "关键词")?;
    detail.write_string(0, 4, "上下文")?;

    for (idx, v) in violations.iter().enumerate() {
        let row = (idx + 1) as u32;
        detail.write_string(row, 0, &sanitize_excel_text(&v.file_name))?;
        detail.write_string(row, 1, &format_time_range(v.start_ms, v.end_ms))?;
        let severity_label = severity_label(v.severity);
        match v.severity.unwrap_or(1) {
            s if s >= 5 => detail.write_string_with_format(row, 2, severity_label, &severity_format_high)?,
            s if s >= 3 => detail.write_string_with_format(row, 2, severity_label, &severity_format_medium)?,
            _ => detail.write_string(row, 2, severity_label)?,
        };
        match v.severity.unwrap_or(1) {
            s if s >= 5 => detail.write_string_with_format(row, 3, &sanitize_excel_text(&v.word), &keyword_format_high)?,
            s if s >= 3 => detail.write_string_with_format(row, 3, &sanitize_excel_text(&v.word), &keyword_format_medium)?,
            _ => detail.write_string_with_format(row, 3, &sanitize_excel_text(&v.word), &keyword_format)?,
        };
        detail.write_string_with_format(row, 4, &sanitize_excel_text(&v.context), &wrap_format)?;
    }

    let transcript_sheet = workbook.add_worksheet();
    transcript_sheet.set_name("转写内容")?;
    transcript_sheet.write_string(0, 0, "文件名")?;
    transcript_sheet.write_string(0, 1, "转写文本")?;
    let mut row = 1u32;
    for (file_name, text) in merge_transcript_text(transcripts) {
        for (chunk_idx, chunk) in split_excel_cell_chunks(&sanitize_excel_text(&text)).into_iter().enumerate() {
            let display_name = if chunk_idx == 0 {
                sanitize_excel_text(&file_name)
            } else {
                format!("{}（续{}）", sanitize_excel_text(&file_name), chunk_idx)
            };
            transcript_sheet.write_string(row, 0, &display_name)?;
            transcript_sheet.write_string_with_format(row, 1, &chunk, &wrap_format)?;
            row += 1;
        }
    }

    workbook.save(output)?;
    Ok(())
}

fn merge_transcript_text(transcripts: &[ExportTranscript]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut index_by_file: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    for t in transcripts {
        let idx = if let Some(idx) = index_by_file.get(&t.file_name) {
            *idx
        } else {
            let idx = out.len();
            index_by_file.insert(t.file_name.clone(), idx);
            out.push((t.file_name.clone(), String::new()));
            idx
        };

        let segment = t.text.trim();
        if segment.is_empty() {
            continue;
        }
        let text = &mut out[idx].1;
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(segment);
    }

    out
}

fn format_time_range(start_ms: Option<i64>, end_ms: Option<i64>) -> String {
    match (start_ms, end_ms) {
        (Some(start), Some(end)) => format!("{} - {}", format_ms(start), format_ms(end)),
        (Some(start), None) => format!("{} - -", format_ms(start)),
        (None, Some(end)) => format!("- - {}", format_ms(end)),
        (None, None) => "-".into(),
    }
}

fn format_ms(ms: i64) -> String {
    let ms = ms.max(0) as u64;
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn compute_elapsed_sec(created_at: &str, finished_at: Option<&str>) -> String {
    let Some(finished_at) = finished_at else {
        return "-".into();
    };
    let created = DateTime::parse_from_rfc3339(created_at);
    let finished = DateTime::parse_from_rfc3339(finished_at);
    match (created, finished) {
        (Ok(c), Ok(f)) => f.signed_duration_since(c).num_seconds().to_string(),
        _ => "-".into(),
    }
}

fn sanitize_excel_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        let is_valid = ch == '\t'
            || ch == '\n'
            || ch == '\r'
            || (0x20..=0xD7FF).contains(&code)
            || (0xE000..=0xFFFD).contains(&code)
            || (0x10000..=0x10FFFF).contains(&code);
        if is_valid {
            out.push(ch);
        }
    }
    out
}

fn split_excel_cell_chunks(input: &str) -> Vec<String> {
    const MAX_LEN: usize = 32767;
    if input.chars().count() <= MAX_LEN {
        return vec![input.to_string()];
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;
    for ch in input.chars() {
        current.push(ch);
        count += 1;
        if count >= MAX_LEN {
            chunks.push(current);
            current = String::new();
            count = 0;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn severity_label(severity: Option<i64>) -> &'static str {
    match severity.unwrap_or(1) {
        s if s >= 5 => "S5-严重",
        s if s >= 3 => "S3-高危",
        2 => "S2-中等",
        _ => "S1-一般",
    }
}
