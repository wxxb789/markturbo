use mt_core::settings::Language;

/// Exhaustive localized copy for the inline agent field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum S {
    AcceptHint,
    RejectHint,
    DismissHint,
    IncludeOn,
    IncludeOff,
    ScopeHint,
    Selected,
    Proposed,
}

impl S {
    pub(super) fn text(self, language: Language) -> &'static str {
        match language {
            Language::English => match self {
                S::AcceptHint => "accept",
                S::RejectHint => "reject",
                S::DismissHint => "dismiss",
                S::IncludeOn => "Surrounding section: on",
                S::IncludeOff => "Surrounding section: off",
                S::ScopeHint => "Only the selected bytes are sent by default.",
                S::Selected => "Selected text",
                S::Proposed => "Proposed text",
            },
            Language::Chinese => match self {
                S::AcceptHint => "接受",
                S::RejectHint => "拒绝",
                S::DismissHint => "关闭",
                S::IncludeOn => "周围段落：开",
                S::IncludeOff => "周围段落：关",
                S::ScopeHint => "默认只发送选中的字节。",
                S::Selected => "选中的文本",
                S::Proposed => "建议文本",
            },
        }
    }
}
