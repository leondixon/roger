use crate::Size;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FilesAction {
    Retry,
    Copy(FileCopy),
    SortColumn(usize),
    ResetSort,
    ToggleRawView,
    SetRawView(bool),
    SetBackdrop(FileBackdrop),
    ReloadPreview,
    Zoom(ImageZoom),
    ImageMeasured { source: String, natural: Size },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageZoom {
    In,
    Out,
    Actual,
    Fit,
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
