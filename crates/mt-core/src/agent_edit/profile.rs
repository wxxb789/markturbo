//! The built-in, non-overridable `pi` read-only profile.
//!
//! argv is assembled here and nowhere else; [`PiProfile::verify_argv`] refuses
//! any list missing one of the mandatory tool-disabling flags or carrying a
//! flag the profile never uses. The model and provider configuration is a
//! restricted `models.json` generated inside the per-invocation agent
//! directory: its API key is an `$ENV` reference, never a command hook and
//! never a secret written to disk.

use std::fmt;
use std::path::Path;

use super::AgentEditError;

/// The adapter profile's stable name, disclosed on the consent card.
pub const PROFILE_NAME: &str = "pi";
/// The exact release the mandatory flag set and wire schema were verified on.
pub const PROFILE_VERSION: &str = "1.10.0";
/// The provider id the generated `models.json` defines.
pub const PROVIDER_ID: &str = "markturbo-inline";
/// The environment variable the generated `models.json` reads its key from.
pub const API_KEY_ENV: &str = "MARKTURBO_AGENT_EDIT_KEY";

/// Flags every invocation must carry: print mode, JSON events, an isolated
/// config directory, and every tool, extension, MCP, skill, prompt-template,
/// theme and context-file surface disabled.
pub const MANDATORY_FLAGS: [&str; 12] = [
    "--print",
    "--mode",
    "--agent-dir",
    "--no-session",
    "--no-tools",
    "--no-extensions",
    "--no-mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
    "--no-context-files",
    "--no-approve",
];

/// The flag-only switches the profile permits, exactly once each.
const BOOLEAN_FLAGS: [&str; 10] = [
    "--print",
    "--no-session",
    "--no-tools",
    "--no-extensions",
    "--no-mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
    "--no-context-files",
    "--no-approve",
];

/// The value-carrying switches the profile permits, exactly once each. Every
/// other flag — a custom executable or prompt, an extension, an inline
/// credential, a positional argument — is outside the built-in profile.
const VALUE_FLAGS: [&str; 4] = ["--mode", "--agent-dir", "--provider", "--model"];

/// The wire API pi uses for the configured MarkTurbo endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentEditApi {
    OpenAiCompletions,
    OpenAiResponses,
    AnthropicMessages,
}

impl AgentEditApi {
    pub const fn id(self) -> &'static str {
        match self {
            Self::OpenAiCompletions => "openai-completions",
            Self::OpenAiResponses => "openai-responses",
            Self::AnthropicMessages => "anthropic-messages",
        }
    }
}

/// The non-secret endpoint plus the in-memory credential one run uses.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentEditProvider {
    api: AgentEditApi,
    base_url: String,
    model: String,
    api_key: String,
}

impl fmt::Debug for AgentEditProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentEditProvider")
            .field("api", &self.api)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

impl AgentEditProvider {
    /// Validate the configured endpoint, model and in-memory credential.
    pub fn new(
        api: AgentEditApi,
        base_url: &str,
        model: &str,
        api_key: &str,
    ) -> Result<Self, AgentEditError> {
        let url =
            url::Url::parse(base_url.trim()).map_err(|_| AgentEditError::ProviderConfigInvalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none_or(str::is_empty)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(AgentEditError::ProviderConfigInvalid);
        }
        let model = model.trim();
        if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
            return Err(AgentEditError::ProviderConfigInvalid);
        }
        if api_key.is_empty() || api_key.chars().any(char::is_control) {
            return Err(AgentEditError::ProviderConfigInvalid);
        }
        Ok(Self {
            api,
            base_url: base_url.trim().to_owned(),
            model: model.to_owned(),
            api_key: api_key.to_owned(),
        })
    }

    pub const fn api(&self) -> AgentEditApi {
        self.api
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// The in-memory credential, for the isolated child's environment only.
    pub(super) fn api_key(&self) -> &str {
        &self.api_key
    }

    /// The restricted model configuration written into the isolated agent
    /// directory: one provider, one model, an `$ENV` key reference, and no
    /// command hook anywhere.
    pub(super) fn models_json(&self) -> String {
        serde_json::json!({
            "$schema": "https://pi.dev/schemas/models.schema.json",
            "providers": {
                PROVIDER_ID: {
                    "baseUrl": self.base_url,
                    "api": self.api.id(),
                    "apiKey": format!("${API_KEY_ENV}"),
                    "models": [{ "id": self.model }],
                }
            }
        })
        .to_string()
    }
}

/// The built-in `pi` profile: a marker type, so its argv rules have one owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PiProfile;

impl PiProfile {
    pub const fn name(self) -> &'static str {
        PROFILE_NAME
    }

    pub const fn version(self) -> &'static str {
        PROFILE_VERSION
    }

    /// The full argument list (without the program) for one run.
    pub fn argv(self, agent_dir: &Path, provider: &AgentEditProvider) -> Vec<String> {
        self.argv_for(agent_dir, provider.model())
    }

    /// The full argument list for `model`, split out so verification compares
    /// against the same owner that builds it.
    fn argv_for(self, agent_dir: &Path, model: &str) -> Vec<String> {
        vec![
            "--print".to_owned(),
            "--mode".to_owned(),
            "json".to_owned(),
            "--agent-dir".to_owned(),
            agent_dir.to_string_lossy().into_owned(),
            "--no-session".to_owned(),
            "--no-tools".to_owned(),
            "--no-extensions".to_owned(),
            "--no-mcp".to_owned(),
            "--no-skills".to_owned(),
            "--no-prompt-templates".to_owned(),
            "--no-themes".to_owned(),
            "--no-context-files".to_owned(),
            "--no-approve".to_owned(),
            "--provider".to_owned(),
            PROVIDER_ID.to_owned(),
            "--model".to_owned(),
            model.to_owned(),
        ]
    }

    /// Refuse any argv that is not exactly the profile's safe shape: every
    /// permitted switch appears once, every value pair is the expected one,
    /// and no other token appears at all. An unknown flag, a repeated flag, a
    /// positional argument or an invalid provider/model fails closed.
    pub fn verify_argv(
        self,
        argv: &[String],
        agent_dir: &Path,
        model: &str,
    ) -> Result<(), AgentEditError> {
        let agent_dir = agent_dir.to_string_lossy();
        // Refuse a model the profile would never put in the value slot, even
        // when the caller passes it as the expected value.
        if model.trim().is_empty()
            || model.trim() != model
            || model.len() > 200
            || model.chars().any(char::is_control)
        {
            return Err(AgentEditError::ForbiddenFlag);
        }
        let mut seen: Vec<&str> = Vec::with_capacity(MANDATORY_FLAGS.len() + VALUE_FLAGS.len());
        let mut index = 0;
        while index < argv.len() {
            let flag = argv[index].as_str();
            if flag.chars().any(char::is_control) {
                return Err(AgentEditError::ForbiddenFlag);
            }
            let value = if BOOLEAN_FLAGS.contains(&flag) {
                None
            } else if VALUE_FLAGS.contains(&flag) {
                let value = argv.get(index + 1).ok_or(AgentEditError::ForbiddenFlag)?;
                if value.chars().any(char::is_control) {
                    return Err(AgentEditError::ForbiddenFlag);
                }
                Some(value.as_str())
            } else {
                return Err(AgentEditError::ForbiddenFlag);
            };
            if seen.contains(&flag) {
                return Err(AgentEditError::ForbiddenFlag);
            }
            seen.push(flag);
            match (flag, value) {
                ("--mode", Some("json")) => {}
                ("--agent-dir", Some(value)) if value == agent_dir.as_ref() => {}
                ("--provider", Some(PROVIDER_ID)) => {}
                ("--model", Some(value)) if value == model => {}
                (_, None) => {}
                _ => return Err(AgentEditError::ForbiddenFlag),
            }
            index += if value.is_some() { 2 } else { 1 };
        }
        for flag in MANDATORY_FLAGS {
            if !seen.contains(&flag) {
                return Err(AgentEditError::MandatoryFlagMissing);
            }
        }
        for flag in ["--provider", "--model"] {
            if !seen.contains(&flag) {
                return Err(AgentEditError::MandatoryFlagMissing);
            }
        }
        Ok(())
    }

    /// The default-deny environment of one run: OS runtime variables only,
    /// the isolated agent and home directories, and the disclosed provider
    /// key. Everything else in the host process is unreachable.
    pub(super) fn environment(
        self,
        agent_dir: &Path,
        home: &Path,
        temp: &Path,
        provider: &AgentEditProvider,
    ) -> Result<Vec<(String, String)>, AgentEditError> {
        let mut env = Vec::with_capacity(10);
        let temp = temp.to_string_lossy().into_owned();
        let home = home.to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            let system_root = std::env::var("SystemRoot")
                .or_else(|_| std::env::var("WINDIR"))
                .map_err(|_| AgentEditError::HostEnvironmentUnavailable)?;
            env.push(("PATH".to_owned(), format!("{system_root}\\System32")));
            env.push(("SYSTEMROOT".to_owned(), system_root.clone()));
            env.push(("WINDIR".to_owned(), system_root));
            env.push(("TEMP".to_owned(), temp.clone()));
            env.push(("TMP".to_owned(), temp));
            env.push(("USERPROFILE".to_owned(), home.clone()));
            env.push(("LOCALAPPDATA".to_owned(), home.clone()));
            env.push(("APPDATA".to_owned(), home));
        }
        #[cfg(unix)]
        {
            env.push((
                "PATH".to_owned(),
                "/usr/bin:/bin:/usr/sbin:/sbin".to_owned(),
            ));
            env.push(("TMPDIR".to_owned(), temp));
            env.push(("HOME".to_owned(), home));
        }
        env.push((
            "PI_CODING_AGENT_DIR".to_owned(),
            agent_dir.to_string_lossy().into_owned(),
        ));
        env.push((API_KEY_ENV.to_owned(), provider.api_key().to_owned()));
        Ok(env)
    }
}
