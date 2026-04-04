use crate::db::DbState;
use chrono::{DateTime, Local};
use rust_xlsxwriter::{Workbook, XlsxError};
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
    category: Option<String>,
    context: String,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
}

#[derive(Debug)]
struct ExportTranscript {
    file_name: String,
    seg_index: i64,
    start_ms: i64,
    end_ms: i64,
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
            "SELECT t.file_name, v.word, v.category, v.context, v.start_ms, v.end_ms
             FROM violations v
             JOIN tasks t ON t.id = v.task_id
             WHERE t.status = 'succeeded'
             ORDER BY v.id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExportViolation {
                file_name: r.get(0)?,
                word: r.get(1)?,
                category: r.get(2)?,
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
            "SELECT t.file_name, v.word, v.category, v.context, v.start_ms, v.end_ms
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
                category: r.get(2)?,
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
            "SELECT t.file_name, tr.seg_index, tr.start_ms, tr.end_ms, tr.text
             FROM transcripts tr
             JOIN tasks t ON t.id = tr.task_id
             WHERE t.status = 'succeeded'
             ORDER BY t.created_at ASC, tr.seg_index ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ExportTranscript {
                file_name: r.get(0)?,
                seg_index: r.get(1)?,
                start_ms: r.get(2)?,
                end_ms: r.get(3)?,
                text: r.get(4)?,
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
            "SELECT t.file_name, tr.seg_index, tr.start_ms, tr.end_ms, tr.text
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
                seg_index: r.get(1)?,
                start_ms: r.get(2)?,
                end_ms: r.get(3)?,
                text: r.get(4)?,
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
        summary.write_string(row, 1, &t.file_name)?;
        summary.write_string(row, 2, &t.status)?;
        summary.write_number(row, 3, t.violation_cnt as f64)?;
        summary.write_string(row, 4, t.finished_at.as_deref().unwrap_or("-"))?;
        summary.write_string(row, 5, t.model.as_deref().unwrap_or("-"))?;
        summary.write_string(row, 6, t.backend.as_deref().unwrap_or("-"))?;
        let elapsed = compute_elapsed_sec(&t.created_at, t.finished_at.as_deref());
        summary.write_string(row, 7, &elapsed)?;
    }

    let detail = workbook.add_worksheet();
    detail.set_name("明细")?;
    detail.write_string(0, 0, "文件名")?;
    detail.write_string(0, 1, "违规词")?;
    detail.write_string(0, 2, "分类")?;
    detail.write_string(0, 3, "上下文")?;
    detail.write_string(0, 4, "开始时间(ms)")?;
    detail.write_string(0, 5, "结束时间(ms)")?;

    for (idx, v) in violations.iter().enumerate() {
        let row = (idx + 1) as u32;
        detail.write_string(row, 0, &v.file_name)?;
        detail.write_string(row, 1, &v.word)?;
        detail.write_string(row, 2, v.category.as_deref().unwrap_or("-"))?;
        detail.write_string(row, 3, &v.context)?;
        detail.write_string(row, 4, &v.start_ms.map(|x| x.to_string()).unwrap_or_else(|| "-".into()))?;
        detail.write_string(row, 5, &v.end_ms.map(|x| x.to_string()).unwrap_or_else(|| "-".into()))?;
    }

    let transcript_sheet = workbook.add_worksheet();
    transcript_sheet.set_name("转写")?;
    transcript_sheet.write_string(0, 0, "文件名")?;
    transcript_sheet.write_string(0, 1, "序号")?;
    transcript_sheet.write_string(0, 2, "开始时间(ms)")?;
    transcript_sheet.write_string(0, 3, "结束时间(ms)")?;
    transcript_sheet.write_string(0, 4, "文本")?;

    for (idx, t) in transcripts.iter().enumerate() {
        let row = (idx + 1) as u32;
        transcript_sheet.write_string(row, 0, &t.file_name)?;
        transcript_sheet.write_number(row, 1, t.seg_index as f64)?;
        transcript_sheet.write_number(row, 2, t.start_ms as f64)?;
        transcript_sheet.write_number(row, 3, t.end_ms as f64)?;
        transcript_sheet.write_string(row, 4, &t.text)?;
    }

    workbook.save(output)?;
    Ok(())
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
