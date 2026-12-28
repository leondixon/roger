use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DocMode {
    #[default]
    Read,
    Split,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CommentFilter {
    #[default]
    Open,
    Sent,
    Resolved,
    All,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DocumentAction {
    Load(String),
    SetMode {
        artifact_id: String,
        mode: DocMode,
    },
    Overwrite(String),
    KeepEditing(String),
    UseFile(String),
    Copy(String),
    CopyFormatted {
        artifact_id: String,
        record_line: Option<usize>,
    },
    SaveToDisk(String),
    OpenExternally(String),
    Reveal(String),
    Compare {
        artifact_id: String,
        version: Option<i64>,
    },
    Restore {
        artifact_id: String,
        version: i64,
    },

    ToggleComments(String),
    SelectComment {
        artifact_id: String,
        annotation_id: String,
    },
    FilterComments(CommentFilter),
    ShowPassage {
        artifact_id: String,
        text: String,
        heading: Option<String>,
    },
    AddComment(String),
    AddQuoteComment(String),
    QuoteSelection {
        artifact_id: String,
        quote: String,
        heading: Option<String>,
    },
    CancelQuote,
    EditComment(String),
    SaveComment,
    CancelCommentEdit,
    DeleteComment(String),
    SetCommentStatus {
        annotation_id: String,
        status: String,
    },
    SendComments(String),

    ToggleSideChat(String),
    CloseSideChat(String),
    SelectSideChat {
        artifact_id: String,
        chat_id: String,
    },
    NewSideChat(String),
    DiscussPassage {
        artifact_id: String,
        text: String,
        heading: Option<String>,
    },
    RemoveQuote {
        chat_id: String,
        quote_id: String,
    },
    UseStarter {
        chat_id: String,
        prompt: String,
    },
    SendSideChat {
        artifact_id: String,
        chat_id: String,
    },
    ApplySideChat {
        artifact_id: String,
        chat_id: String,
    },
    ApplySideChatEdit {
        artifact_id: String,
        chat_id: String,
        edit_id: Option<String>,
        keep_open: bool,
    },
    ResolveSideChat {
        artifact_id: String,
        chat_id: String,
    },
    ReopenSideChat {
        artifact_id: String,
        chat_id: String,
    },
    StepSideChat {
        artifact_id: String,
        delta: i32,
    },
    OpenAnnotationHistory(String),
    DismissResolveCard(String),
    DiscardSideChat {
        artifact_id: String,
        chat_id: String,
    },
    SideChatToThread {
        artifact_id: String,
        chat_id: String,
    },
    UndoEdit {
        artifact_id: String,
        chat_id: String,
        edit_id: String,
        undone: bool,
    },
    SetSideChatModel {
        artifact_id: String,
        chat_id: String,
        model: Option<String>,
    },
    ViewBase(bool),
}
