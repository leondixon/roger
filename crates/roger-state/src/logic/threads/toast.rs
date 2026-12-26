#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToastVariant {
    Success,
    Error,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastNotice {
    pub message: String,
    pub variant: ToastVariant,
    /// None keeps the toast's usual duration.
    pub duration_ms: Option<u64>,
}

impl ToastNotice {
    pub fn new(variant: ToastVariant, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            variant,
            duration_ms: None,
        }
    }

    pub fn lasting(self, duration_ms: u64) -> Self {
        Self {
            duration_ms: Some(duration_ms),
            ..self
        }
    }
}
