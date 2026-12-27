use crate::features::inspector::OpenFile;
use crate::logic::integrations::file_target::{find_artifact_for_path, is_image_path};
use crate::logic::integrations::file_viewer::{
    json_extension_for_path, parse_csv_table, parse_json_for_viewer, CsvTable, JsonView,
    MAX_TABLE_ROWS,
};
use crate::logic::integrations::table_view::{
    csv_delimiter_for_path, detect_numeric_columns, parse_numeric_cell,
};
use crate::{AppState, BackendEffect};
use roger_core::{
    FileBackdrop, FileCopy, FilesAction, ImageZoom, InspectorAction, InspectorTab, NativeAction,
    Size, UiAction, UiCommand,
};
use roger_protocol::{
    artifact_media_path, task_image_path, ApiCommand, ChatCommand, FileViewerContent,
    ReviewCommand,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

pub const CSV_FILTER_FIELD: &str = "file-csv-filter";
pub const FILE_LINES: &str = "file-lines";
const WIDTH_SAMPLE_ROWS: usize = 200;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesState {
    pub content: Option<FileViewerContent>,
    pub unavailable: Option<String>,
    pub table: Option<CsvTable>,
    pub column_widths: Vec<f32>,
    pub numeric_columns: Vec<bool>,
    pub show_raw: bool,
    pub shown_rows: Vec<usize>,
    pub filter: String,
    pub sort: Option<(usize, bool)>,
    pub json: Option<JsonView>,
    pub backdrop: FileBackdrop,
    pub reloads: u32,
    pub zoom: Option<u16>,
    pub measured: Option<(String, Size)>,
}

const ZOOM_STEP: u16 = 25;
const MIN_ZOOM: u16 = 25;
const MAX_ZOOM: u16 = 800;

impl FilesState {
    pub fn image_size(&self, source: &str) -> Option<Size> {
        let (measured, size) = self.measured.as_ref()?;
        (measured == source).then_some(*size)
    }

    fn zoom_to(&mut self, step: ImageZoom) {
        let current = self.zoom.unwrap_or(100);
        self.zoom = match step {
            ImageZoom::In => Some((current + ZOOM_STEP).min(MAX_ZOOM)),
            ImageZoom::Out => Some(current.saturating_sub(ZOOM_STEP).max(MIN_ZOOM)),
            ImageZoom::Actual => Some(100),
            ImageZoom::Fit => None,
        };
    }
}

impl AppState {
    pub(crate) fn apply_files(&mut self, action: FilesAction) -> Option<BackendEffect> {
        match action {
            FilesAction::Retry => return self.read_linked_file(),
            FilesAction::Copy(what) => return self.copy_from_file(what),
            FilesAction::SortColumn(column) => {
                let files = &mut self.features.files;
                files.sort = match files.sort {
                    Some((sorted, false)) if sorted == column => Some((column, true)),
                    Some((sorted, true)) if sorted == column => None,
                    _ => Some((column, false)),
                };
                self.order_rows();
            }
            FilesAction::ResetSort => {
                self.features.files.sort = None;
                self.order_rows();
            }
            FilesAction::ToggleRawView => {
                self.features.files.show_raw = !self.features.files.show_raw;
            }
            FilesAction::SetRawView(raw) => {
                self.features.files.show_raw = raw;
            }
            FilesAction::SetBackdrop(backdrop) => self.features.files.backdrop = backdrop,
            FilesAction::ReloadPreview => self.features.files.reloads += 1,
            FilesAction::Zoom(step) => self.features.files.zoom_to(step),
            FilesAction::ImageMeasured { source, natural } => {
                self.features.files.measured = Some((source, natural));
            }
        }
        None
    }

    pub fn shown_image_source(&self) -> Option<String> {
        if let Some(open) = self.features.inspector.open_file.as_ref() {
            if let Some(task_id) = open.task_id.as_ref().filter(|_| is_image_path(&open.path)) {
                return Some(task_image_path(task_id, &open.path));
            }
            let file = self.features.files.content.as_ref()?;
            return matches!(file.viewer_kind.as_str(), "image" | "svg")
                .then(|| file.raw_url.clone());
        }
        if self.inspector_tab == InspectorTab::Artifacts {
            let task_id = self.inspector_task_id.as_deref()?;
            let artifact = self.effective_artifact(task_id)?;
            if artifact.kind == "image" {
                let inline = artifact
                    .content
                    .as_deref()
                    .map(str::trim)
                    .filter(|content| {
                        content.starts_with("data:")
                            || content.starts_with("http://")
                            || content.starts_with("https://")
                    });
                return match (inline, &artifact.path) {
                    (Some(data), _) => Some(data.to_string()),
                    (None, Some(_)) => Some(artifact_media_path(&artifact.id)),
                    (None, None) => None,
                };
            }
        }
        None
    }

    pub fn file_image_measurement(
        &self,
        lookup: impl FnOnce(&str) -> Option<Size>,
    ) -> Option<UiAction> {
        let source = self.shown_image_source()?;
        let natural = lookup(&source)?;
        (self.features.files.image_size(&source) != Some(natural))
            .then(|| FilesAction::ImageMeasured { source, natural }.into())
    }

    pub fn inspector_open(&self) -> bool {
        self.inspector_task_id.is_some() || self.features.inspector.open_file.is_some()
    }

    pub(crate) fn open_linked_file(
        &mut self,
        task_id: Option<String>,
        path: String,
        line: Option<u32>,
        line_end: Option<u32>,
    ) -> Option<BackendEffect> {
        let published = find_artifact_for_path(&self.artifacts, &path, task_id.as_deref());
        if let Some(id) = published.map(|artifact| artifact.id.clone()) {
            return self.apply_inspector(InspectorAction::ShowArtifact(id));
        }
        self.features.files = FilesState::default();
        self.features.shell.fields.remove(CSV_FILTER_FIELD);
        self.inspector_task_id.clone_from(&task_id);
        self.features.inspector.open_file = Some(OpenFile {
            task_id,
            path,
            line,
            line_end,
            file: None,
        });
        self.read_linked_file()
    }

    fn read_linked_file(&mut self) -> Option<BackendEffect> {
        let open = self.features.inspector.open_file.as_ref()?;
        let path = open.path.clone();
        match open.task_id.clone() {
            // why: the picture is fetched by its address, so there is nothing to read first.
            Some(_) if is_image_path(&path) => None,
            Some(task_id) => self.request(ReviewCommand::ReadFile { task_id, path }),
            None => {
                let Some(chat_id) = self.chat.as_ref().map(|chat| chat.id.clone()) else {
                    self.features.files.unavailable = Some("Roger isn’t ready yet.".into());
                    return None;
                };
                self.features.files.unavailable = None;
                self.request(ChatCommand::ReadFile { chat_id, path })
            }
        }
    }

    pub(crate) fn file_read_failed(&self, command: &ApiCommand) -> bool {
        let open = self.features.inspector.open_file.as_ref();
        open.is_some_and(|open| match command {
            ApiCommand::Review(ReviewCommand::ReadFile { task_id, path }) => {
                open.task_id.as_ref() == Some(task_id) && open.path == *path
            }
            ApiCommand::Chat(ChatCommand::ReadFile { path, .. }) => {
                open.task_id.is_none() && open.path == *path
            }
            _ => false,
        })
    }

    pub(crate) fn chat_file_read(&mut self, path: &str, file: FileViewerContent) {
        let open = self.features.inspector.open_file.as_ref();
        if !open.is_some_and(|open| open.task_id.is_none() && open.path == path) {
            return;
        }
        let line = open.and_then(|open| open.line);
        let content = file.content.as_deref().unwrap_or_default();
        let extension = file.extension.as_deref();
        match file.viewer_kind.as_str() {
            "csv" if line.is_none() => {
                let tabs = extension.is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
                self.load_table(content, if tabs { '\t' } else { ',' });
            }
            "json" => {
                let view = parse_json_for_viewer(content, extension);
                let show_raw = line.is_some() || !view.parses();
                self.features.files.json = Some(view);
                self.features.files.show_raw = show_raw;
            }
            _ => {}
        }
        self.features.files.content = Some(file);
        self.reveal_line();
    }

    pub(crate) fn thread_file_read(&mut self, path: &str) {
        let Some(open) = self.features.inspector.open_file.as_ref() else {
            return;
        };
        let Some(content) = open
            .file
            .as_ref()
            .and_then(|file| file.content.as_deref())
            .filter(|content| !content.contains('\0'))
        else {
            return;
        };
        let has_line = open.line.is_some();
        let content = content.to_string();
        if let Some(delimiter) = csv_delimiter_for_path(path) {
            self.load_table(&content, delimiter);
            self.features.files.show_raw = has_line;
        } else if let Some(ext) = json_extension_for_path(path) {
            let view = parse_json_for_viewer(&content, Some(ext));
            let show_raw = has_line || !view.parses();
            self.features.files.json = Some(view);
            self.features.files.show_raw = show_raw;
        }
    }

    fn load_table(&mut self, content: &str, delimiter: char) {
        let table = parse_csv_table(content, delimiter, MAX_TABLE_ROWS);
        self.features.files.column_widths = column_widths(&table);
        self.features.files.numeric_columns = detect_numeric_columns(&table);
        self.features.files.table = Some(table);
        self.order_rows();
    }

    pub(crate) fn reveal_line(&mut self) {
        let open = self.features.inspector.open_file.as_ref();
        if let Some(line) = open.and_then(|open| open.line) {
            self.pending_effects
                .push(BackendEffect::Ui(UiCommand::ScrollToRow {
                    id: FILE_LINES.into(),
                    row: line.saturating_sub(1) as usize,
                }));
        }
    }

    pub(crate) fn sync_file_filter(&mut self) {
        if self.features.files.table.is_none() {
            return;
        }
        let typed = self.field_text(CSV_FILTER_FIELD).trim();
        if typed != self.features.files.filter {
            self.features.files.filter = typed.to_string();
            self.order_rows();
        }
    }

    fn order_rows(&mut self) {
        let files = &mut self.features.files;
        let Some(table) = &files.table else {
            return;
        };
        let query = files.filter.to_lowercase();
        let mut shown: Vec<usize> = (0..table.rows.len())
            .filter(|&row| {
                query.is_empty()
                    || table.rows[row]
                        .iter()
                        .any(|cell| cell.to_lowercase().contains(&query))
            })
            .collect();
        if let Some((column, descending)) = files.sort {
            let cell = |row: usize| table.rows[row].get(column).map_or("", |cell| cell.trim());
            shown.sort_by(|&a, &b| {
                let order = compare_cells(cell(a), cell(b));
                if descending {
                    order.reverse()
                } else {
                    order
                }
            });
        }
        files.shown_rows = shown;
    }

    fn copy_from_file(&mut self, what: FileCopy) -> Option<BackendEffect> {
        let json = self.features.files.json.as_ref();
        let (key, text) = match what {
            FileCopy::Content => {
                let thread = self.features.inspector.open_file.as_ref();
                let thread = thread.and_then(|open| open.file.as_ref()?.content.as_ref());
                let chat = self.features.files.content.as_ref();
                let text = thread.or_else(|| chat?.content.as_ref())?;
                ("file-content".to_string(), text.clone())
            }
            FileCopy::FormattedJson => match json? {
                JsonView::Document { formatted, .. } => {
                    ("file-formatted".to_string(), formatted.clone())
                }
                JsonView::Lines { .. } => return None,
            },
            FileCopy::Record(line) => match json? {
                JsonView::Lines { records, .. } => {
                    let record = records.iter().find(|record| record.line == line)?;
                    (format!("file-record-{line}"), record.formatted.clone())
                }
                JsonView::Document { .. } => return None,
            },
        };
        self.mark_copied(key);
        Some(BackendEffect::Native(NativeAction::CopyText(text)))
    }
}

pub fn is_markdown_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".md", ".markdown", ".mdx"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

fn column_widths(table: &CsvTable) -> Vec<f32> {
    (0..table.headers.len())
        .map(|column| {
            let cells = table.rows.iter().take(WIDTH_SAMPLE_ROWS);
            let longest = cells
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count())
                .chain([table.headers[column].chars().count() + 2])
                .max()
                .unwrap_or_default();
            longest.clamp(6, 40) as f32 * 7.5 + 16.0
        })
        .collect()
}

fn compare_cells(a: &str, b: &str) -> Ordering {
    if let (Some(a), Some(b)) = (parse_numeric_cell(a), parse_numeric_cell(b)) {
        return a.total_cmp(&b);
    }
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    let digits = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| {
        let mut run = String::new();
        while let Some(digit) = chars.next_if(char::is_ascii_digit) {
            run.push(digit);
        }
        let trimmed = run.trim_start_matches('0');
        (trimmed.len(), trimmed.to_string())
    };
    loop {
        let order = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                digits(&mut a).cmp(&digits(&mut b))
            }
            (Some(_), Some(_)) => a.next().cmp(&b.next()),
            (x, y) => return x.is_some().cmp(&y.is_some()),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_sort_by_number_then_by_natural_text() {
        let mut cells = vec!["row 10", "Row 2", "-3", "12", "2.5", ""];
        cells.sort_by(|a, b| compare_cells(a, b));
        assert_eq!(cells, ["", "-3", "2.5", "12", "Row 2", "row 10"]);
    }

    #[test]
    fn a_closed_file_of_rogers_can_be_returned_to() {
        let mut state = AppState::empty_live(crate::DEFAULT_BACKEND_URL, false);
        state.apply_action(
            InspectorAction::OpenFile {
                task_id: None,
                path: "notes.txt".into(),
                line: None,
                line_end: None,
            }
            .into(),
        );
        assert!(state.inspector_open());
        state.apply_action(roger_core::UiAction::CloseOverlay);
        assert!(!state.inspector_open());
        state.now_ms += 1_000;
        state.navigate(crate::logic::threads::navigation_history::NavDirection::Forward);
        assert!(state.inspector_open());
    }

    #[test]
    fn thread_csv_and_tsv_files_parse_as_sortable_tables_with_raw_toggle() {
        let mut state = AppState::empty_live(crate::DEFAULT_BACKEND_URL, false);
        state.apply_action(
            InspectorAction::OpenFile {
                task_id: Some("otask_1".into()),
                path: "reports/metrics.csv".into(),
                line: None,
                line_end: None,
            }
            .into(),
        );
        let file = roger_protocol::TaskFileResponse {
            path: "reports/metrics.csv".into(),
            display_path: "reports/metrics.csv".into(),
            content: Some("service,latency,errors\napi,12.5ms,2\nworker,4.1ms,15\ncache,1.0ms,0\n".into()),
            ..Default::default()
        };
        let csv_cmd: ApiCommand = ReviewCommand::ReadFile {
            task_id: "otask_1".into(),
            path: "reports/metrics.csv".into(),
        }
        .into();
        state.apply_response(
            &csv_cmd,
            roger_protocol::ApiResponse::Review(roger_protocol::ReviewReply::ReadFile(Box::new(file))),
        );
        assert!(!state.features.files.show_raw);
        assert_eq!(state.features.files.numeric_columns, vec![false, true, true]);
        assert_eq!(state.features.files.shown_rows, vec![0, 1, 2]);

        state.apply_action(FilesAction::SortColumn(1).into());
        assert_eq!(state.features.files.shown_rows, vec![2, 1, 0]);
        state.apply_action(FilesAction::SortColumn(1).into());
        assert_eq!(state.features.files.shown_rows, vec![0, 1, 2]);
        state.apply_action(FilesAction::ToggleRawView.into());
        assert!(state.features.files.show_raw);

        state.apply_action(
            InspectorAction::OpenFile {
                task_id: Some("otask_1".into()),
                path: "reports/data.tsv".into(),
                line: Some(2),
                line_end: None,
            }
            .into(),
        );
        let tsv = roger_protocol::TaskFileResponse {
            path: "reports/data.tsv".into(),
            display_path: "reports/data.tsv".into(),
            content: Some("name\tcount\nalpha\t10\nbeta\t2\n".into()),
            ..Default::default()
        };
        let tsv_cmd: ApiCommand = ReviewCommand::ReadFile {
            task_id: "otask_1".into(),
            path: "reports/data.tsv".into(),
        }
        .into();
        state.apply_response(
            &tsv_cmd,
            roger_protocol::ApiResponse::Review(roger_protocol::ReviewReply::ReadFile(Box::new(tsv))),
        );
        assert!(state.features.files.show_raw);
        assert_eq!(state.features.files.numeric_columns, vec![false, true]);
        assert_eq!(state.features.files.table.as_ref().unwrap().rows.len(), 2);
    }

    #[test]
    fn thread_json_files_default_to_formatted_when_valid_and_source_when_invalid() {
        let mut state = AppState::empty_live(crate::DEFAULT_BACKEND_URL, false);
        let open_and_read = |state: &mut AppState, path: &str, content: &str, line: Option<u32>| {
            state.apply_action(
                InspectorAction::OpenFile {
                    task_id: Some("otask_1".into()),
                    path: path.into(),
                    line,
                    line_end: None,
                }
                .into(),
            );
            let cmd: ApiCommand = ReviewCommand::ReadFile {
                task_id: "otask_1".into(),
                path: path.into(),
            }
            .into();
            state.apply_response(
                &cmd,
                roger_protocol::ApiResponse::Review(roger_protocol::ReviewReply::ReadFile(
                    Box::new(roger_protocol::TaskFileResponse {
                        path: path.into(),
                        display_path: path.into(),
                        content: Some(content.into()),
                        ..Default::default()
                    }),
                )),
            );
        };

        open_and_read(&mut state, "config.jsonc", "{ // note\n  \"a\": 1,\n}", None);
        assert!(!state.features.files.show_raw);
        assert!(matches!(
            state.features.files.json.as_ref(),
            Some(JsonView::Document { error: None, .. })
        ));
        state.apply_action(FilesAction::SetRawView(true).into());
        assert!(state.features.files.show_raw);
        state.apply_action(FilesAction::SetRawView(false).into());
        assert!(!state.features.files.show_raw);

        open_and_read(&mut state, "broken.json", "{not valid", None);
        assert!(state.features.files.show_raw);
        assert!(matches!(
            state.features.files.json.as_ref(),
            Some(JsonView::Document { error: Some(_), .. })
        ));

        open_and_read(&mut state, "events.jsonl", "{\"id\":1}\n{\"id\":2}\n", None);
        assert!(!state.features.files.show_raw);
        assert!(matches!(
            state.features.files.json.as_ref(),
            Some(JsonView::Lines { records, .. }) if records.len() == 2
        ));

        open_and_read(&mut state, "bad.jsonl", "plain text\nmore text\n", None);
        assert!(state.features.files.show_raw);

        open_and_read(&mut state, "config.json", "{\"a\":1}", Some(1));
        assert!(state.features.files.show_raw);
    }
}
