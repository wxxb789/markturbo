use mt_core::settings::Language;

/// Exhaustive localized copy for the revision field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum S {
    Accept,
    Reject,
    Accepted,
    Rejected,
    Undo,
    Done,
    Decided(usize, usize),
    NotApplied(usize),
    CannotApply,
    OtherDocument,
    ReviewAgain,
    Move,
    Copy,
    Copied,
    Dismiss,
    Hunk(usize),
    Proposed,
}

impl S {
    pub(super) fn text(self, language: Language) -> String {
        match language {
            Language::English => match self {
                S::Accept => "Accept".to_owned(),
                S::Reject => "Reject".to_owned(),
                S::Accepted => "Accepted".to_owned(),
                S::Rejected => "Rejected".to_owned(),
                S::Undo => "Undo".to_owned(),
                S::Done => "Done".to_owned(),
                S::Decided(n, m) => format!("{n} of {m} decided"),
                S::NotApplied(n) => format!("{n} not applied"),
                S::CannotApply => {
                    "Can't apply — this section was edited since the review.".to_owned()
                }
                S::OtherDocument => "This Revision belongs to another document".to_owned(),
                S::ReviewAgain => "Review again".to_owned(),
                S::Move => "Move".to_owned(),
                S::Copy => "Copy".to_owned(),
                S::Copied => "Approved result copied to the clipboard.".to_owned(),
                S::Dismiss => "Dismiss".to_owned(),
                S::Hunk(n) => format!("Revision hunk {n}"),
                S::Proposed => "Proposed text".to_owned(),
            },
            Language::Chinese => match self {
                S::Accept => "接受".to_owned(),
                S::Reject => "拒绝".to_owned(),
                S::Accepted => "已接受".to_owned(),
                S::Rejected => "已拒绝".to_owned(),
                S::Undo => "撤销".to_owned(),
                S::Done => "完成".to_owned(),
                S::Decided(n, m) => format!("已决定 {n} / {m}"),
                S::NotApplied(n) => format!("{n} 项未应用"),
                S::CannotApply => "无法应用——此段落自审查后已被修改。".to_owned(),
                S::OtherDocument => "此修订属于另一个文档".to_owned(),
                S::ReviewAgain => "重新审查".to_owned(),
                S::Move => "切换".to_owned(),
                S::Copy => "复制".to_owned(),
                S::Copied => "已将批准后的文本复制到剪贴板。".to_owned(),
                S::Dismiss => "关闭提示".to_owned(),
                S::Hunk(n) => format!("修订片段 {n}"),
                S::Proposed => "建议的文本".to_owned(),
            },
        }
    }
}
