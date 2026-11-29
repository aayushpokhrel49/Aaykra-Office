//! Non-blocking notification toasts.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub title: String,
    pub message: String,
}

impl Toast {
    pub fn new(id: u64, kind: ToastKind, title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id,
            kind,
            title: title.into(),
            message: message.into(),
        }
    }
}
