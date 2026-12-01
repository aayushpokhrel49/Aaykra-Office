//! UI-independent document and file-format identifiers.
//!
//! These types are shared by the file layer, the Android bridge, and the
//! desktop shell. Keeping them free of GPUI lets non-UI consumers use the
//! document models without linking a windowing toolkit.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocKind {
    Writer,
    Calc,
    Slides,
    Pdf,
}

impl DocKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Writer => "Writer",
            Self::Calc => "Calc",
            Self::Slides => "Slides",
            Self::Pdf => "PDF Studio",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Writer => "DOC",
            Self::Calc => "XLS",
            Self::Slides => "PPT",
            Self::Pdf => "PDF",
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::Writer => "docx",
            Self::Calc => "xlsx",
            Self::Slides => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub fn default_format(self) -> FileFormat {
        match self {
            Self::Writer => FileFormat::Docx,
            Self::Calc => FileFormat::Xlsx,
            Self::Slides => FileFormat::Pptx,
            Self::Pdf => FileFormat::Pdf,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileFormat {
    Docx,
    Markdown,
    Text,
    Xlsx,
    Csv,
    Pptx,
    Pdf,
}

impl FileFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Markdown => "md",
            Self::Text => "txt",
            Self::Xlsx => "xlsx",
            Self::Csv => "csv",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Docx => "Word document",
            Self::Markdown => "Markdown",
            Self::Text => "Plain text",
            Self::Xlsx => "Excel workbook",
            Self::Csv => "CSV spreadsheet",
            Self::Pptx => "PowerPoint presentation",
            Self::Pdf => "PDF document",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "docx" => Some(Self::Docx),
            "md" | "markdown" => Some(Self::Markdown),
            "txt" => Some(Self::Text),
            "xlsx" => Some(Self::Xlsx),
            "csv" => Some(Self::Csv),
            "pptx" => Some(Self::Pptx),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    pub fn supports(self, kind: DocKind) -> bool {
        match kind {
            DocKind::Writer => matches!(self, Self::Docx | Self::Markdown | Self::Text | Self::Pdf),
            DocKind::Calc => matches!(self, Self::Xlsx | Self::Csv | Self::Pdf),
            DocKind::Slides => matches!(self, Self::Pptx | Self::Pdf),
            DocKind::Pdf => matches!(self, Self::Pdf),
        }
    }

    pub fn is_export_only(self, kind: DocKind) -> bool {
        self == Self::Pdf && kind != DocKind::Pdf
    }

    pub fn filter_extensions(kind: DocKind) -> &'static [&'static str] {
        match kind {
            DocKind::Writer => &["docx", "md", "txt", "pdf"],
            DocKind::Calc => &["xlsx", "csv", "pdf"],
            DocKind::Slides => &["pptx", "pdf"],
            DocKind::Pdf => &["pdf"],
        }
    }
}
