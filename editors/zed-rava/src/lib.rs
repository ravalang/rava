use zed_extension_api::{self as zed, LanguageServerId, Result};

struct Rava;
impl zed::Extension for Rava {
    fn new() -> Self {
        Self
    }
    fn language_server_command(
        &mut self,
        id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let settings = zed::settings::LspSettings::for_worktree(id.as_ref(), worktree)?;
        let mut args = vec![];
        let mut env = vec![];
        let configured = settings.binary.and_then(|binary| {
            args = binary.arguments.unwrap_or_default();
            env = binary.env.unwrap_or_default().into_iter().collect();
            binary.path
        });
        server_command(configured, args, env, || worktree.which("rava-lsp"))
    }
    fn language_server_initialization_options(
        &mut self,
        id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<Option<zed::serde_json::Value>> {
        Ok(zed::settings::LspSettings::for_worktree(id.as_ref(), worktree)?.initialization_options)
    }
}
fn server_command(
    configured: Option<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    lookup: impl FnOnce() -> Option<String>,
) -> Result<zed::Command> {
    let command = configured.or_else(lookup).filter(|path| !path.is_empty()).ok_or("rava-lsp is unavailable. Build Rava and put rava-lsp on PATH, or configure lsp.rava-lsp.binary.path.")?;
    Ok(zed::Command { command, args, env })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_launcher_preserves_arguments_and_environment() {
        let result = server_command(
            Some("/a path/rava-lsp".into()),
            vec!["--trace".into()],
            vec![("TEST".into(), "value".into())],
            || panic!("explicit binary must take precedence"),
        )
        .unwrap();
        assert_eq!(result.command, "/a path/rava-lsp");
        assert_eq!(result.args, ["--trace"]);
        assert_eq!(result.env, [("TEST".into(), "value".into())]);
        assert_eq!(
            server_command(None, vec![], vec![], || Some("from-path".into()))
                .unwrap()
                .command,
            "from-path"
        );
        assert!(server_command(None, vec![], vec![], || None).is_err());
    }
    #[test]
    fn manifest_declares_the_shipped_language_server_grammar_and_snippets() {
        let value: toml::Value = include_str!("../extension.template.toml").parse().unwrap();
        assert_eq!(value["id"].as_str(), Some("rava"));
        assert_eq!(value["schema_version"].as_integer(), Some(1));
        assert_eq!(
            value["grammars"]["rava"]["rev"].as_str(),
            Some("@@GRAMMAR_REV@@")
        );
        assert_eq!(
            value["language_servers"]["rava-lsp"]["languages"][0].as_str(),
            Some("Rava")
        );
        assert_eq!(value["languages"][0].as_str(), Some("languages/rava"));
        assert_eq!(value["snippets"][0].as_str(), Some("./snippets/rava.json"));
    }
}

zed::register_extension!(Rava);
