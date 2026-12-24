//! Bounded read-only `bash` tool over the semantic VFS.
//!
//! The tool parses a small command language directly over the VFS face. It
//! never starts a host shell and never writes persistent data; writes go
//! through the `data` tool.

use std::sync::Arc;
use std::time::Instant;

use mm_llm::ToolSchema;
use serde_json::{json, Value};
use vfs_projection::VfsError;

use crate::runtime::{
    EnvironmentExec, EnvironmentFiles, LsInfoOptions, SchedulesManage, TasksManage, ToolResult, ToolsExecute,
};
use crate::vfs::tree::{is_known_vfs_path, normalize_path};

pub const COMMAND_LIMIT: usize = 512;
const TRUNCATION_MARKER: &str = "\n[output truncated]";
const SUPPORTED: &str =
    "ls, lsinfo, cat, head, tail, stat, find, grep, rdf query, rdf traverse, rdf explain";

const WRITE_COMMANDS: &[&str] = &[
    "echo", "mkdir", "touch", "rm", "rmdir", "mv", "cp", "dd", "tee", "truncate", "ln", "chmod",
    "chown", "sed", "awk", "perl", "python", "python3", "sh", "bash", "zsh", "curl", "wget", "nc",
    "tar", "unzip", "install", "patch", "git",
];

/// The model-facing tool description.
#[must_use]
pub fn bash_tool_schema() -> ToolSchema {
    ToolSchema {
        name: "bash".into(),
        description: format!(
            "Run one read-only command on the semantic VFS. Always pass a JSON \
             object with a string `command` field, for example \
             {{\"command\":\"ls /projects\"}}. The working directory is / and \
             relative paths resolve from it. Supported: {SUPPORTED}. Use the \
             data tool to change persistent data."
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

/// Read-only command executor bound to the semantic VFS face.
pub struct BashTools {
    files: Arc<dyn EnvironmentFiles>,
    output_limit: usize,
    cwd: String,
    tasks: Option<Arc<dyn TasksManage>>,
    schedules: Option<Arc<dyn SchedulesManage>>,
}

impl BashTools {
    #[must_use]
    pub fn new(files: Arc<dyn EnvironmentFiles>, output_limit: usize) -> Self {
        Self {
            files,
            output_limit: output_limit.max(1),
            cwd: "/".into(),
            tasks: None,
            schedules: None,
        }
    }

    /// Set the working directory for relative paths. Defaults to `/`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        let raw = cwd.into();
        let normalized = if raw.starts_with('/') {
            normalize_path(&raw).unwrap_or_else(|_| "/".into())
        } else {
            normalize_path(&format!("/{raw}")).unwrap_or_else(|_| "/".into())
        };
        self.cwd = if is_known_vfs_path(&normalized) {
            normalized
        } else {
            "/".into()
        };
        self
    }

    /// Current working directory for relative paths.
    #[must_use]
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// Attach the task face for `ps` and `kill`.
    #[must_use]
    pub fn with_tasks(mut self, tasks: Arc<dyn TasksManage>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// Attach the scheduler face for `sched`.
    #[must_use]
    pub fn with_schedules(mut self, schedules: Arc<dyn SchedulesManage>) -> Self {
        self.schedules = Some(schedules);
        self
    }

    /// Run one command through the same safe interpreter. Used by scripts.
    pub fn run_command(&self, command: &str, deadline: Option<Instant>) -> ToolResult {
        self.run(command, deadline)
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
        let command = command.trim();
        if command.is_empty() {
            return Err("empty command".into());
        }
        if command == "rdf" || command.starts_with("rdf ") {
            let output = self.run_rdf(command)?;
            check_deadline(deadline)?;
            return Ok(output);
        }
        check_shell_syntax(command)?;
        if command == "ps" || command.starts_with("ps ") {
            let tasks = self.tasks.as_ref().ok_or_else(|| "task process commands are not available".to_string())?;
            let rest = command.strip_prefix("ps").unwrap_or("").trim();
            let output = tasks.ps_report(rest, None).map_err(|error| error.to_string())?;
            check_deadline(deadline)?;
            return Ok(output);
        }
        if command == "kill" || command.starts_with("kill ") {
            let tasks = self.tasks.as_ref().ok_or_else(|| "task process commands are not available".to_string())?;
            let rest = command.strip_prefix("kill").unwrap_or("").trim();
            let output = tasks.kill_command(rest, None).map_err(|error| error.to_string())?;
            check_deadline(deadline)?;
            return Ok(output);
        }
        if command == "sched" || command.starts_with("sched ") {
            let schedules = self.schedules.as_ref().ok_or_else(|| "scheduler is not available".to_string())?;
            let rest = command.strip_prefix("sched").unwrap_or("").trim();
            let output = schedules.execute_command(rest).map_err(|error| error.to_string())?;
            check_deadline(deadline)?;
            return Ok(output);
        }
        let words = tokenize(command)?;
        if words.is_empty() {
            return Err("empty command".into());
        }
        let name = words[0].as_str();
        if WRITE_COMMANDS.contains(&name) {
            return Err(format!(
                "denied: `{name}` is not allowed because bash is read-only; use the data tool to change persistent data"
            ));
        }
        let output = match name {
            "ls" => {
                expect_args(&words, 0, 1, "ls [path]")?;
                let path = match words.get(1) {
                    Some(path) => self.vfs_path(path)?,
                    None => self.vfs_path(&self.cwd)?,
                };
                let mut items = self.files.list(&path).map_err(vfs_error)?;
                items.sort();
                line_output(items)
            }
            "cat" => {
                expect_args(&words, 1, 1, "cat <path>")?;
                let path = self.vfs_path(&words[1])?;
                self.read_text(&path)?
            }
            "head" => {
                expect_args(&words, 1, 2, "head <path> [lines]")?;
                let path = self.vfs_path(&words[1])?;
                let lines = parse_count(words.get(2), 10)?;
                let text = self.read_text(&path)?;
                let selected: Vec<&str> = text.lines().take(lines).collect();
                join_lines(&selected)
            }
            "tail" => {
                expect_args(&words, 1, 2, "tail <path> [lines]")?;
                let path = self.vfs_path(&words[1])?;
                let lines = parse_count(words.get(2), 10)?;
                let text = self.read_text(&path)?;
                let all: Vec<&str> = text.lines().collect();
                let start = all.len().saturating_sub(lines);
                join_lines(&all[start..])
            }
            "stat" => {
                expect_args(&words, 1, 1, "stat <path>")?;
                let path = self.vfs_path(&words[1])?;
                let stat = self.files.stat(&path).map_err(vfs_error)?;
                format!(
                    "id: {}\nsize: {}\nmedia_type: {}\nversion: {}\nis_dir: {}\n",
                    stat.id, stat.size, stat.media_type, stat.version, stat.is_dir
                )
            }
            "find" => {
                expect_args(&words, 1, 2, "find <path> [depth]")?;
                let path = self.vfs_path(&words[1])?;
                let depth = parse_count(words.get(2), 4)?.clamp(1, 8);
                let mut found = Vec::new();
                self.find(&path, depth, &mut found)?;
                line_output(found)
            }
            "grep" => {
                expect_args(&words, 2, 2, "grep <text> <path>")?;
                let path = self.vfs_path(&words[2])?;
                let mut matches = Vec::new();
                self.grep(&path, &words[1], 4, &mut matches)?;
                line_output(matches)
            }
            "lsinfo" => {
                let options = parse_lsinfo_options(&words[1..])?;
                let path = match options.2 {
                    Some(path) => self.vfs_path(&path)?,
                    None => self.vfs_path(&self.cwd)?,
                };
                self.files.lsinfo(&path, &options.1).map_err(vfs_error)?
            }
            "cd" | "export" | "env" | "source" | "." => {
                return Err(format!(
                    "denied: `{name}` is not allowed; supported: {SUPPORTED}"
                ));
            }
            _ => return Err(format!("unknown command `{name}`; supported: {SUPPORTED}")),
        };
        check_deadline(deadline)?;
        Ok(output)
    }

    fn run_rdf(&self, command: &str) -> Result<String, String> {
        let rest = command
            .strip_prefix("rdf")
            .expect("caller checked the rdf prefix")
            .trim();
        if rest.is_empty() {
            return Err("usage: rdf query QUERY | rdf traverse PATH | rdf explain PATH".into());
        }
        let (sub, argument) = match rest.split_once(char::is_whitespace) {
            Some((sub, argument)) => (sub, argument.trim()),
            None => (rest, ""),
        };
        let output = match sub {
            "query" => {
                if argument.is_empty() {
                    return Err("usage: rdf query SELECT ...".into());
                }
                for forbidden in [';', '|', '&', '`', '$', '\n', '\r'] {
                    if argument.contains(forbidden) {
                        return Err(format!(
                            "denied: shell metacharacter `{forbidden}` is not allowed"
                        ));
                    }
                }
                self.files.rdf_query(argument).map_err(vfs_error)?
            }
            "traverse" => {
                let path = self.vfs_path(argument)?;
                self.files.rdf_traverse(&path).map_err(vfs_error)?
            }
            "explain" => {
                let path = self.vfs_path(argument)?;
                self.files.rdf_explain(&path).map_err(vfs_error)?
            }
            other => {
                return Err(format!(
                    "unknown rdf subcommand `{other}`; use query, traverse, or explain"
                ))
            }
        };
        Ok(output)
    }

    fn read_text(&self, path: &str) -> Result<String, String> {
        let stat = self.files.stat(path).map_err(vfs_error)?;
        if stat.is_dir {
            return Err(format!("is a directory: {path}"));
        }
        let bytes = self.files.read(path).map_err(vfs_error)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn find(&self, path: &str, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
        out.push(path.to_string());
        if depth == 0 {
            return Ok(());
        }
        let stat = self.files.stat(path).map_err(vfs_error)?;
        if !stat.is_dir {
            return Ok(());
        }
        let mut names = self.files.list(path).map_err(vfs_error)?;
        names.sort();
        for name in names {
            let child = if path == "/" {
                format!("/{name}")
            } else {
                format!("{path}/{name}")
            };
            self.find(&child, depth - 1, out)?;
        }
        Ok(())
    }

    fn grep(
        &self,
        path: &str,
        needle: &str,
        depth: usize,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        let stat = self.files.stat(path).map_err(vfs_error)?;
        if stat.is_dir {
            if depth == 0 {
                return Ok(());
            }
            let mut names = self.files.list(path).map_err(vfs_error)?;
            names.sort();
            for name in names {
                let child = if path == "/" {
                    format!("/{name}")
                } else {
                    format!("{path}/{name}")
                };
                self.grep(&child, needle, depth - 1, out)?;
            }
            return Ok(());
        }
        let bytes = self.files.read(path).map_err(vfs_error)?;
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            if line.contains(needle) {
                out.push(format!("{path}:{line}"));
            }
        }
        Ok(())
    }

    /// Resolve a model path against the working directory, reject traversal,
    /// and require that it stays in the Talk semantic VFS. Host paths are
    /// denied before any lookup.
    fn vfs_path(&self, raw: &str) -> Result<String, String> {
        let joined = if raw.starts_with('/') {
            raw.to_string()
        } else if self.cwd == "/" {
            format!("/{raw}")
        } else {
            format!("{}/{raw}", self.cwd.trim_end_matches('/'))
        };
        let path = normalize_path(&joined).map_err(vfs_error)?;
        if !is_known_vfs_path(&path) {
            return Err(format!("denied: path is outside the Talk VFS: {path}"));
        }
        Ok(path)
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
            return ToolResult::failure(
                "arguments need a string field `command`, for example {\"command\":\"ls /projects\"}",
            );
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

fn vfs_error(error: VfsError) -> String {
    error.to_string()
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

fn join_lines(lines: &[&str]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    format!("{}\n", lines.join("\n"))
}

fn line_output(lines: Vec<String>) -> String {
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

/// Parse `lsinfo` options and optional path. Returns `(unused, options, path)`.
fn parse_lsinfo_options(
    args: &[String],
) -> Result<(bool, LsInfoOptions, Option<String>), String> {
    let mut options = LsInfoOptions::default();
    let mut path: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if arg.starts_with('-') && arg.len() > 1 {
            let flags: Vec<char> = arg[1..].chars().collect();
            let mut flag_index = 0usize;
            while flag_index < flags.len() {
                match flags[flag_index] {
                    'l' => options.long = true,
                    'r' => options.recursive = true,
                    'a' => options.all = true,
                    'd' => {
                        let value = if flag_index + 1 < flags.len() {
                            Some(flags[flag_index + 1..].iter().collect::<String>())
                        } else {
                            index += 1;
                            args.get(index).cloned()
                        };
                        let Some(value) = value else {
                            return Err("lsinfo -d needs a depth".into());
                        };
                        let depth = value
                            .parse::<usize>()
                            .map_err(|_| format!("not a number: {value}"))?;
                        if depth == 0 || depth > 4 {
                            return Err("lsinfo depth must be 1 to 4".into());
                        }
                        options.depth = Some(depth);
                        break;
                    }
                    other => return Err(format!("unknown lsinfo option `-{other}`")),
                }
                flag_index += 1;
            }
        } else if path.is_none() {
            path = Some(arg.clone());
        } else {
            return Err("usage: lsinfo [-r] [-l] [-a] [-d N] [PATH]".into());
        }
        index += 1;
    }
    Ok((false, options, path))
}

/// Reject shell operators, redirection, expansion, and newlines up front.
pub(crate) fn check_shell_syntax(input: &str) -> Result<(), String> {
    if input.contains('\n') || input.contains('\r') {
        return Err("newlines are not supported".into());
    }
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(mark) = quote {
            if mark == '"' && ch == '\\' {
                escaped = true;
            } else if ch == mark {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '\\' => escaped = true,
            '>' | '<' => {
                return Err(
                    "denied: redirection is not supported because bash is read-only".into(),
                )
            }
            ';' | '|' | '&' | '`' => {
                return Err(format!(
                    "denied: shell operator `{ch}` is not supported"
                ))
            }
            '$' => return Err("denied: variable expansion is not supported".into()),
            '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')' => {
                return Err(format!(
                    "denied: shell expansion `{ch}` is not supported"
                ))
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    if escaped {
        return Err("dangling escape in command".into());
    }
    Ok(())
}

pub(crate) fn tokenize(input: &str) -> Result<Vec<String>, String> {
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
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    if escaped {
        return Err("dangling escape in command".into());
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::DataService;
    use crate::rdf::RdfStore;
    use crate::runtime::{DataStore, IdentityService};
    use crate::vfs::VfsFiles;

    fn tools(output_limit: usize) -> (Arc<RdfStore>, Arc<DataService>, BashTools) {
        let store = Arc::new(RdfStore::in_memory().unwrap());
        let data = Arc::new(
            DataService::open(
                store.clone(),
                crate::DataSettings::default(),
                Some("You are Talk, a helper."),
            )
            .unwrap(),
        );
        let files: Arc<dyn EnvironmentFiles> = Arc::new(
            VfsFiles::with_data(store.clone(), store.clone(), data.clone()).unwrap(),
        );
        (store, data, BashTools::new(files, output_limit))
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
    fn read_commands_work_and_writes_are_denied() {
        let (store, data, tool) = tools(8192);
        assert!(bash(&tool, "echo 'Ada' > /user/name.txt").error.contains("denied"));
        assert_eq!(store.read_name().unwrap(), None);
        data.apply(&[crate::DataBatchItem::Set {
            key: "user.name".into(),
            value: "Ada".into(),
        }])
        .unwrap();
        let read = bash(&tool, "cat /user/name.txt");
        assert!(read.ok, "{}", read.error);
        assert_eq!(read.stdout, "The user's name is: Ada");
        let read_value = bash(&tool, "cat /user/name");
        assert!(read_value.ok, "{}", read_value.error);
        assert_eq!(read_value.stdout, "Ada");
        let list = bash(&tool, "ls /user");
        assert!(list.ok, "{}", list.error);
        assert!(list.stdout.contains("name.txt"));
        let info = bash(&tool, "lsinfo /");
        assert!(info.ok, "{}", info.error);
        assert!(info.stdout.contains("user/"));
    }

    #[test]
    fn unsupported_syntax_write_commands_and_host_paths_fail_clean() {
        let (_store, _data, tool) = tools(8192);
        for command in [
            "cat /user/name.txt | cat",
            "cat /user/name.txt; ls /",
            "cat /user/name.txt && ls /",
            "cat /user/$(id)",
            "cat /user/`id`",
            "echo $HOME",
            "cat /user/*",
            "rm /user/name.txt",
            "mkdir /user/new",
            "touch /user/new",
            "mv /user/a /user/b",
            "cp /user/a /user/b",
            "cat /etc/passwd",
            "cat /user/../etc/passwd",
            "cd /user",
            "bash -c id",
            "",
        ] {
            let result = bash(&tool, command);
            assert!(!result.ok, "{command}");
            let text = format!("{} {}", result.error, result.stdout);
            assert!(
                text.contains("denied")
                    || text.contains("supported")
                    || text.contains("empty command")
                    || text.contains("not supported"),
                "{command}: {text}"
            );
        }
    }

    #[test]
    fn relative_paths_resolve_from_cwd_for_ls_and_lsinfo() {
        let (_store, data, tool) = tools(8192);
        data.apply(&[crate::DataBatchItem::Set {
            key: "projects.language".into(),
            value: "Rust".into(),
        }])
        .unwrap();
        assert_eq!(tool.cwd(), "/");
        let list = bash(&tool, "ls projects/");
        assert!(list.ok, "{}", list.error);
        assert!(list.stdout.contains("language"), "{}", list.stdout);
        let info = bash(&tool, "lsinfo projects");
        assert!(info.ok, "{}", info.error);
        assert!(info.stdout.contains("language"), "{}", info.stdout);
        let read = bash(&tool, "cat projects/language");
        assert!(read.ok, "{}", read.error);
        assert_eq!(read.stdout, "Rust");
        let info_root = bash(&tool, "lsinfo");
        assert!(info_root.ok, "{}", info_root.error);
        assert!(info_root.stdout.contains("projects/"), "{}", info_root.stdout);
        let escape = bash(&tool, "cat ../etc/passwd");
        assert!(!escape.ok);
        assert!(
            escape.error.contains("traversal") || escape.error.contains("denied"),
            "{}",
            escape.error
        );
        let scoped = tool.with_cwd("/projects");
        let list_scoped = bash(&scoped, "ls");
        assert!(list_scoped.ok, "{}", list_scoped.error);
        assert!(list_scoped.stdout.contains("language"), "{}", list_scoped.stdout);
        let info_scoped = bash(&scoped, "lsinfo");
        assert!(info_scoped.ok, "{}", info_scoped.error);
        assert!(info_scoped.stdout.contains("language"), "{}", info_scoped.stdout);
    }

    #[test]
    fn command_length_is_limited() {
        let (_store, _data, tool) = tools(8192);
        let long = format!("cat /{}", "a".repeat(COMMAND_LIMIT));
        let result = bash(&tool, &long);
        assert!(!result.ok);
        assert!(result.error.contains("too long"), "{}", result.error);
    }
}
