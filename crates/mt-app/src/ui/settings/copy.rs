//! Copy for the Settings page. Exhaustive match so missing translations fail at
//! compile time.

use mt_core::settings::Language;

#[derive(Clone, Copy)]
pub(super) enum S {
    Endpoint,
    BaseUrlHint,
    ProviderDefault,
    TargetLanguagePlaceholder,
    TargetLanguageHint,
    ReplacementKey,
    NoKeySaved,
    KeySavedStored,
    KeySavedSession,
    KeyFromEnvironment,
    Replace,
    Remove,
    ChineseFont,
    DownloadAndApply,
    Retry,
    FontAbsent,
    FontDownloading,
    FontApplying,
    FontInstalled,
    FontRemoving,
    FontRemoved,
    FontFailedNetwork,
    FontFailedVerification,
    FontFailedDisk,
    FontFailedRegistration,
    FontFailedRemoval,
}

pub(super) fn s(key: S, language: Language) -> &'static str {
    match language {
        Language::English => match key {
            S::Endpoint => "Endpoint",
            S::BaseUrlHint => {
                "Leave empty for the default endpoint. Remote hosts require HTTPS; plain HTTP \
                 is allowed only for numeric loopback addresses (e.g. 127.0.0.1:11434/v1)."
            }
            S::ProviderDefault => "Wire format default",
            S::TargetLanguagePlaceholder => "zh",
            S::TargetLanguageHint => "A language name or code, e.g. zh, ja, German.",
            S::ReplacementKey => "Enter API key or token",
            S::NoKeySaved => "No credential stored",
            S::KeySavedStored => "Credential stored securely for this endpoint",
            S::KeySavedSession => "Key saved for this session only",
            S::KeyFromEnvironment => "Key taken from the environment",
            S::Replace => "Replace",
            S::Remove => "Remove",
            S::ChineseFont => "Chinese font",
            S::DownloadAndApply => "Download and apply",
            S::Retry => "Retry",
            S::FontAbsent => "Not installed. Chinese text uses the system's font.",
            S::FontDownloading => "Downloading",
            S::FontApplying => "Applying…",
            S::FontInstalled => "Installed and applied: Chinese text is set in Source Han Sans CN.",
            S::FontRemoving => "Removing…",
            S::FontRemoved => {
                "Removed. Chinese text keeps Source Han Sans CN until MarkTurbo restarts."
            }
            S::FontFailedNetwork => {
                "Download failed: could not reach the font server. Nothing was installed \
                 — check your connection and press Retry."
            }
            S::FontFailedVerification => {
                "Download failed: the file was not the expected font, so it was discarded."
            }
            S::FontFailedDisk => {
                "The font file could not be saved or read back in MarkTurbo's data folder."
            }
            S::FontFailedRegistration => "The font could not be registered and was not applied.",
            S::FontFailedRemoval => {
                "Removal failed: the font could not be deleted from MarkTurbo's data folder."
            }
        },
        Language::Chinese => match key {
            S::Endpoint => "端点",
            S::BaseUrlHint => {
                "留空则使用默认端点。远程主机必须使用 HTTPS；仅数字回环地址（如 127.0.0.1:11434/v1）可使用 HTTP。"
            }
            S::ProviderDefault => "协议格式默认值",
            S::TargetLanguagePlaceholder => "zh",
            S::TargetLanguageHint => "语言名称或代码，例如 zh、ja、German。",
            S::ReplacementKey => "输入 API 密钥或令牌",
            S::NoKeySaved => "未存储凭据",
            S::KeySavedStored => "此端点的凭据已安全存储",
            S::KeySavedSession => "密钥仅在本次会话中有效",
            S::KeyFromEnvironment => "密钥来自环境变量",
            S::Replace => "替换",
            S::Remove => "移除",
            S::ChineseFont => "中文字体",
            S::DownloadAndApply => "下载并应用",
            S::Retry => "重试",
            S::FontAbsent => "未安装。中文使用系统字体。",
            S::FontDownloading => "正在下载",
            S::FontApplying => "正在应用…",
            S::FontInstalled => "已安装并应用：中文使用思源黑体 CN。",
            S::FontRemoving => "正在移除…",
            S::FontRemoved => "已移除。重启 MarkTurbo 前，中文仍使用思源黑体 CN。",
            S::FontFailedNetwork => {
                "下载失败：无法连接字体服务器。未安装任何内容——请检查网络连接后点击“重试”。"
            }
            S::FontFailedVerification => "下载失败：文件与预期字体不符，已丢弃。",
            S::FontFailedDisk => "无法在 MarkTurbo 的数据目录中保存或读回字体文件。",
            S::FontFailedRegistration => "字体注册失败，未能应用。",
            S::FontFailedRemoval => "移除失败：无法从 MarkTurbo 的数据目录中删除字体。",
        },
    }
}
