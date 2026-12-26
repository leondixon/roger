use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FilesAction {
    Retry,
    Copy(FileCopy),
    SortColumn(usize),
    ResetSort,
    SetBackdrop(FileBackdrop),
    ReloadPreview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileCopy {
    Content,
    FormattedJson,
    Record(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FileBackdrop {
    #[default]
    Theme,
    Dark,
    Light,
}
