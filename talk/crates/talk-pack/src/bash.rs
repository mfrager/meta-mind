//! Bounded `bash` tool over the Talk VFS.

use std::sync::Arc;
use std::time::Instant;

use mm_llm::ToolSchema;
use serde_json::{json, Value};
use vfs_bashkit::Shell;
use vfs_projection::VfsError;

use crate::runtime::{EnvironmentExec, EnvironmentFiles, ToolResult, ToolsExecute};
use crate::vfs::NAME_LABEL;

pub const COMMAND_LIMIT: usize = 512;
const TRUNCATION_MARKER: &str = "\n[output truncated]";
const SUPPORTED: &str = "ls, cat, head, tail, stat, find, grep, echo with > and >>, mkdir, touch, rm, mv, cp";

/// The model-facing tool description.
#[must_use]
pub fn bash_tool_schema() -> ToolSchema {
    ToolSchema {
        name: "bash".into(),
        description: format!(
            "Run one command on the VFS with absolute paths. \
             Supported: {SUPPORTED}. Example: echo 'Ada' > /user/name.txt"
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string"}
            },
            "required": ["command"],
            "additionalProperties": false
        }),
    }
}

/// Bash command executor bound to the VFS file face.
pub struct BashTools {
    files: Arc<dyn EnvironmentFiles>,
    output_limit: usize,
}

impl BashTools {
    #[must_use]
    pub fn new(files: Arc<dyn EnvironmentFiles>, output_limit: usize) -> Self {
        Self {
            files,
            output_limit: output_limit.max(1),
        }
    }

    fn run(&self, command: &str, deadline: Option<Instant>) -> ToolResult {
        if command.len() > COMMAND_LIMIT {
            return ToolResult::failure(format!(
                "command is too long (limit {COMMAND_LIMIT} bytes)"
            ));
        }
        match self.run_inner(command, deadline) {
            Ok(stdout) => ToolResult::success(clip_output(stdout, self.output_limit)),
            Err(error) => ToolResult::failure(clip_output(error, self.output_limit)),
        }
    }

    fn run_inner(&self, command: &str, deadline: Option<Instant>) -> Result<String, String> {
        check_deadline(deadline)?;
        let parsed = parse_command(command)?;
        let words = &parsed.words;
        if words.is_empty() {
            return Err(unsupported_syntax());
        }
        let mut shell = self.make_shell()?;
        let name = words[0].as_str();

        let output = match name {
            "echo" => {
                let text = words[1..].join(" ");
                if let Some(redirect) = &parsed.redirect {
                    self.ensure_writable(&redirect.target)?;
                    let data = format!("{text}\n");
                    if redirect.append {
                        shell
                            .append(&redirect.target, data.as_bytes())
                            .map_err(|error| error.to_string())?;
                    } else {
                        shell
                            .write_truncate(&redirect.target, data.as_bytes())
                            .map_err(|error| error.to_string())?;
                    }
                    let mut bytes = shell
                        .cat(&redirect.target)
                        .map_err(|error| error.to_string())?;
                    if redirect.target == "/user/name.txt" {
                        if let Some(rest) = bytes.strip_prefix(NAME_LABEL.as_bytes()) {
                            bytes = rest.to_vec();
                        }
                    }
                    self.files
                        .write(&redirect.target, &bytes)
                        .map_err(|error| error.to_string())?;
                    String::new()
                } else {
                    format!("{text}\n")
                }
            }
            "cat" => {
                no_redirect(&parsed.redirect, "cat <path>")?;
                expect_args(words, 1, 1, "cat <path>")?;
                require_abs(&words[1])?;
                String::from_utf8_lossy(&shell.cat(&words[1]).map_err(|error| error.to_string())?)
                    .into_owned()
            }
            "ls" => {
                no_redirect(&parsed.redirect, "ls [path]")?;
                expect_args(words, 0, 1, "ls [path]")?;
                let path = words.get(1).map(String::as_str).unwrap_or("/");
                require_abs(path)?;
                line_output(shell.ls(path).map_err(|error| error.to_string())?)
            }
            "head" => {
                no_redirect(&parsed.redirect, "head <path> [lines]")?;
                expect_args(words, 1, 2, "head <path> [lines]")?;
                require_abs(&words[1])?;
                let lines = parse_count(words.get(2), 10)?;
                String::from_utf8_lossy(
                    &shell
                        .head(&words[1], lines)
                        .map_err(|error| error.to_string())?,
                )
                .into_owned()
            }
            "tail" => {
                no_redirect(&parsed.redirect, "tail <path> [lines]")?;
                expect_args(words, 1, 2, "tail <path> [lines]")?;
                require_abs(&words[1])?;
                let lines = parse_count(words.get(2), 10)?;
                String::from_utf8_lossy(
                    &shell
                        .tail(&words[1], lines)
                        .map_err(|error| error.to_string())?,
                )
                .into_owned()
            }
            "stat" => {
                no_redirect(&parsed.redirect, "stat <path>")?;
                expect_args(words, 1, 1, "stat <path>")?;
                require_abs(&words[1])?;
                let stat = shell.stat(&words[1]).map_err(|error| error.to_string())?;
                format!(
                    "id: {}\nsize: {}\nmedia_type: {}\nversion: {}\nis_dir: {}\n",
                    stat.id, stat.size, stat.media_type, stat.version, stat.is_dir
                )
            }
            "find" => {
                no_redirect(&parsed.redirect, "find <path> [depth]")?;
                expect_args(words, 1, 2, "find <path> [depth]")?;
                require_abs(&words[1])?;
                let depth = parse_count(words.get(2), 4)?;
                line_output(shell.find(&words[1], depth).map_err(|error| error.to_string())?)
            }
            "grep" => {
                no_redirect(&parsed.redirect, "grep <text> <path>")?;
                expect_args(words, 2, 2, "grep <text> <path>")?;
                require_abs(&words[2])?;
                line_output(
                    shell
                        .grep(&words[2], &words[1])
                        .map_err(|error| error.to_string())?,
                )
            }
            "mkdir" => {
                no_redirect(&parsed.redirect, "mkdir <path>")?;
                expect_args(words, 1, 1, "mkdir <path>")?;
                require_abs(&words[1])?;
                return Err("denied: directories cannot be created in the Talk VFS".into());
            }
            "touch" => {
                no_redirect(&parsed.redirect, "touch <path>")?;
                expect_args(words, 1, 1, "touch <path>")?;
                require_abs(&words[1])?;
                match self.files.stat(&words[1]) {
                    Ok(stat) if stat.is_dir => {
                        return Err("denied: path is a directory".into());
                    }
                    Ok(_) if words[1] == "/user/name.txt" => String::new(),
                    Ok(_) => return Err("denied: path is read-only".into()),
                    Err(error) => return Err(error.to_string()),
                }
            }
            "rm" => {
                no_redirect(&parsed.redirect, "rm <path>")?;
                expect_args(words, 1, 1, "rm <path>")?;
                require_abs(&words[1])?;
                self.files
                    .stat(&words[1])
                    .map_err(|error| error.to_string())?;
                return Err("denied: VFS files cannot be removed".into());
            }
            "mv" => {
                no_redirect(&parsed.redirect, "mv <src> <dst>")?;
                expect_args(words, 2, 2, "mv <src> <dst>")?;
                require_abs(&words[1])?;
                require_abs(&words[2])?;
                self.files
                    .stat(&words[1])
                    .map_err(|error| error.to_string())?;
                return Err("denied: VFS files cannot be moved".into());
            }
            "cp" => {
                no_redirect(&parsed.redirect, "cp <src> <dst>")?;
                expect_args(words, 2, 2, "cp <src> <dst>")?;
                require_abs(&words[1])?;
                require_abs(&words[2])?;
                let bytes = self
                    .files
                    .read(&words[1])
                    .map_err(|error| error.to_string())?;
                self.ensure_writable(&words[2])?;
                self.files
                    .write(&words[2], &bytes)
                    .map_err(|error| error.to_string())?;
                String::new()
            }
            _ => return Err(format!("unknown command `{name}`; supported: {SUPPORTED}")),
        };
        check_deadline(deadline)?;
        Ok(output)
    }

    fn ensure_writable(&self, target: &str) -> Result<(), String> {
        match self.files.stat(target) {
            Ok(stat) if stat.is_dir => Err(format!("denied: {target} is a directory")),
            Ok(_) if target == "/user/name.txt" => Ok(()),
            Ok(_) => Err(format!("denied: {target} is read-only")),
            Err(VfsError::NotFound(_)) => Err(format!("not found: {target}")),
            Err(other) => Err(other.to_string()),
        }
    }

    /// Snapshot the Talk VFS tree into a fresh shell for one command.
    fn make_shell(&self) -> Result<Shell, String> {
        let name = self
            .files
            .read("/user/name.txt")
            .map_err(|error| error.to_string())?;
        let profile = self
            .files
            .read("/user/profile.ttl")
            .map_err(|error| error.to_string())?;
        Ok(Shell::new(vec![
            ("/user/name.txt".to_string(), name),
            ("/user/profile.ttl".to_string(), profile),
        ]))
    }
}

impl EnvironmentExec for BashTools {
    fn execute(&self, command: &str, deadline: Option<Instant>) -> ToolResult {
        self.run(command, deadline)
    }
}

impl ToolsExecute for BashTools {
    fn execute(&self, name: &str, arguments: &str, deadline: Option<Instant>) -> ToolResult {
        if name != "bash" {
            return ToolResult::failure(format!("unknown tool `{name}`"));
        }
        let parsed: Value = match serde_json::from_str(arguments) {
            Ok(value) => value,
            Err(error) => return ToolResult::failure(format!("arguments are not JSON: {error}")),
        };
        let Some(command) = parsed.get("command").and_then(Value::as_str) else {
            return ToolResult::failure("arguments need a string field `command`");
        };
        self.run(command, deadline)
    }
}

fn check_deadline(deadline: Option<Instant>) -> Result<(), String> {
    match deadline {
        Some(limit) if Instant::now() >= limit => Err("timeout: command deadline passed".into()),
        _ => Ok(()),
    }
}

fn clip_output(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    if limit <= TRUNCATION_MARKER.len() {
        let mut end = limit;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        return text;
    }
    let keep = limit - TRUNCATION_MARKER.len();
    let mut end = keep;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str(TRUNCATION_MARKER);
    text
}

fn unsupported_syntax() -> String {
    format!("unsupported shell syntax; supported: {SUPPORTED}")
}

fn no_redirect(redirect: &Option<Redirect>, usage: &str) -> Result<(), String> {
    if redirect.is_some() {
        Err(format!(
            "redirection is supported only with echo; usage: {usage}"
        ))
    } else {
        Ok(())
    }
}

fn expect_args(words: &[String], min: usize, max: usize, usage: &str) -> Result<(), String> {
    let count = words.len().saturating_sub(1);
    if count < min || count > max {
        Err(format!("usage: {usage}"))
    } else {
        Ok(())
    }
}

fn parse_count(value: Option<&String>, default: usize) -> Result<usize, String> {
    match value {
        None => Ok(default),
        Some(text) => text
            .parse::<usize>()
            .map_err(|_| format!("not a number: {text}")),
    }
}

fn require_abs(path: &str) -> Result<(), String> {
    if path.starts_with('/') {
        Ok(())
    } else {
        Err(format!("path must be absolute: {path}"))
    }
}

fn line_output(lines: Vec<String>) -> String {
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

#[derive(Debug, Clone)]
struct Redirect {
    append: bool,
    target: String,
}

#[derive(Debug, Clone)]
struct ParsedCommand {
    words: Vec<String>,
    redirect: Option<Redirect>,
}

fn parse_command(input: &str) -> Result<ParsedCommand, String> {
    let command = input.trim();
    if command.is_empty() {
        return Err("empty command".into());
    }
    let (left, redirect) = split_redirect(command)?;
    let words = tokenize(left)?;
    if words.is_empty() {
        return Err(unsupported_syntax());
    }
    Ok(ParsedCommand { words, redirect })
}

/// Split one optional redirect from the command, outside quotes.
fn split_redirect(input: &str) -> Result<(&str, Option<Redirect>), String> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut offset = 0usize;

    while offset < input.len() {
        let ch = input[offset..]
            .chars()
            .next()
            .expect("offset is inside the string");
        let next = offset + ch.len_utf8();
        if escaped {
            escaped = false;
            offset = next;
            continue;
        }
        if let Some(mark) = quote {
            if mark == '"' && ch == '\\' {
                escaped = true;
            } else if ch == mark {
                quote = None;
            } else if ch == '\n' || ch == '\r' {
                return Err("newlines are not supported".into());
            }
            offset = next;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '\'' | '"' => quote = Some(ch),
            ';' | '|' | '&' | '`' | '<' => return Err(unsupported_syntax()),
            '\n' | '\r' => return Err("newlines are not supported".into()),
            '>' => {
                let append = input[next..].starts_with('>');
                let target_start = if append { next + 1 } else { next };
                let target = input[target_start..].trim();
                if target.is_empty() {
                    return Err("missing path after >".into());
                }
                let target_words = tokenize(target)?;
                if target_words.len() != 1 {
                    return Err("redirection needs one path".into());
                }
                return Ok((
                    input[..offset].trim_end(),
                    Some(Redirect {
                        append,
                        target: target_words[0].clone(),
                    }),
                ));
            }
            _ => {}
        }
        offset = next;
    }
    if escaped {
        return Err("dangling escape in command".into());
    }
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    Ok((input, None))
}

fn tokenize(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            in_token = true;
            escaped = false;
            continue;
        }
        if let Some(mark) = quote {
            if mark == '"' && ch == '\\' {
                escaped = true;
            } else if ch == mark {
                quote = None;
            } else if ch == '\n' || ch == '\r' {
                return Err("newlines are not supported".into());
            } else {
                current.push(ch);
            }
            in_token = true;
            continue;
        }
        match ch {
            '\\' => {
                escaped = true;
                in_token = true;
            }
            '\'' | '"' => {
                quote = Some(ch);
                in_token = true;
            }
            ';' | '|' | '&' | '`' | '<' | '>' => return Err(unsupported_syntax()),
            '$' | '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')' => {
                return Err(unsupported_syntax())
            }
            '\n' | '\r' => return Err("newlines are not supported".into()),
            ch if ch.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            _ => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    if escaped {
        return Err("dangling escape in command".into());
    }
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdf::RdfStore;
    use crate::runtime::IdentityService;
    use crate::vfs::VfsFiles;

    fn tools(output_limit: usize) -> (Arc<RdfStore>, BashTools) {
        let store = Arc::new(RdfStore::in_memory().unwrap());
        let files: Arc<dyn EnvironmentFiles> = Arc::new(
            VfsFiles::new(store.clone(), store.clone()).unwrap(),
        );
        (store, BashTools::new(files, output_limit))
    }

    fn bash(tool: &BashTools, command: &str) -> ToolResult {
        ToolsExecute::execute(
            tool,
            "bash",
            &json!({"command": command}).to_string(),
            None,
        )
    }

    #[test]
    fn bash_echo_then_cat_updates_rdf_name() {
        let (store, tool) = tools(8192);
        let write = bash(&tool, "echo 'Ada' > /user/name.txt");
        assert!(write.ok, "{}", write.error);
        assert_eq!(store.read_name().unwrap().as_deref(), Some("Ada"));
        let read = bash(&tool, "cat /user/name.txt");
        assert!(read.ok, "{}", read.error);
        assert_eq!(read.stdout, "The user's name is: Ada");
        let list = bash(&tool, "ls /user");
        assert!(list.ok, "{}", list.error);
        assert_eq!(list.stdout, "name.txt\nprofile.ttl\n");
    }

    #[test]
    fn unsupported_syntax_and_unknown_commands_fail_clean() {
        let (_store, tool) = tools(8192);
        for command in [
            "echo hi | cat",
            "cat /user/name.txt; ls /",
            "cd /user",
            "cat /user/*",
            "echo $HOME",
            "bash -c id",
            "",
        ] {
            let result = bash(&tool, command);
            assert!(!result.ok, "{command}");
            let text = format!("{} {}", result.error, result.stdout);
            assert!(
                text.contains("supported") || text.contains("empty command"),
                "{command}: {text}"
            );
        }
    }

    #[test]
    fn denied_vfs_writes_and_removals_return_errors() {
        let (store, tool) = tools(8192);
        let write_profile = bash(&tool, "echo 'x' > /user/profile.ttl");
        assert!(!write_profile.ok);
        assert!(write_profile.error.contains("denied"), "{}", write_profile.error);
        let remove_name = bash(&tool, "rm /user/name.txt");
        assert!(!remove_name.ok);
        assert!(remove_name.error.contains("denied"), "{}", remove_name.error);
        let make_dir = bash(&tool, "mkdir /user/new");
        assert!(!make_dir.ok);
        assert!(make_dir.error.contains("denied"), "{}", make_dir.error);
        let missing = bash(&tool, "cat /user/missing.txt");
        assert!(!missing.ok);
        assert!(missing.error.contains("not found"), "{}", missing.error);

        assert!(bash(&tool, "echo 'Ada' > /user/name.txt").ok);
        assert!(store.read_name().unwrap().is_some());
    }

    #[test]
    fn command_limit_and_oversized_output_are_enforced() {
        let (_store, tool) = tools(40);
        let long = format!("echo '{}'", "a".repeat(COMMAND_LIMIT));
        let too_long = bash(&tool, &long);
        assert!(!too_long.ok);
        assert!(too_long.error.contains("too long"), "{}", too_long.error);

        let output = bash(&tool, "cat /user/profile.ttl");
        assert!(output.ok, "{}", output.error);
        assert!(output.stdout.len() <= 40, "len={}", output.stdout.len());
        assert!(output.stdout.ends_with(TRUNCATION_MARKER), "{:?}", output.stdout);
    }

    #[test]
    fn expired_deadline_fails_with_timeout() {
        let (_store, tool) = tools(8192);
        let result = EnvironmentExec::execute(
            &tool,
            "ls /user",
            Some(Instant::now() - std::time::Duration::from_millis(1)),
        );
        assert!(!result.ok);
        assert!(result.error.contains("timeout"), "{}", result.error);
    }
}
