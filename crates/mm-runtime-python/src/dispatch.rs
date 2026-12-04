//! Shell adapter (§14.8): bashkit owns parsing; the backend receives
//! source, args, env, cwd, and limits — never the raw command line. This
//! module is the parse/render half so bashkit can adopt it without a
//! dependency on this crate (same backend callable from another surface).

/// Parsed `python` arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonArguments {
    /// Inline source (`-c`) or staged script source.
    pub source: String,
    /// Filename (`script.py`, `-c`, `-m <module>`).
    pub filename: Option<String>,
    /// Script argv after the filename.
    pub script_args: Vec<String>,
    /// Clean namespace for this execution (`--fresh`).
    pub fresh: bool,
    /// Explicit `--runtime <id>` (policy-gated upstream).
    pub runtime: Option<String>,
    /// Whether stdin is piped.
    pub piped_stdin: bool,
}

/// Parse `python` argv (already split by the shell; never the raw line).
pub fn parse_python_args(argv: &[&str]) -> Result<PythonArguments, String> {
    let mut fresh = false;
    let mut runtime = None;
    let mut rest: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < argv.len() {
        match argv[index] {
            "--fresh" => fresh = true,
            "--runtime" => {
                index += 1;
                runtime = Some(
                    argv.get(index)
                        .ok_or_else(|| "--runtime needs a value".to_string())?
                        .to_string(),
                );
            }
            other => rest.push(other),
        }
        index += 1;
    }
    if rest.is_empty() {
        return Err("python: expected `script.py [args]`, `-c <src>`, or `-m <module>`".into());
    }
    if rest[0] == "-i" {
        return Err("python: interactive `-i` is rejected (write a script instead)".into());
    }
    if rest[0] == "-c" {
        let source = rest
            .get(1)
            .ok_or_else(|| "python -c needs source".to_string())?
            .to_string();
        return Ok(PythonArguments {
            source,
            filename: Some("-c".into()),
            script_args: rest[2..].iter().map(|arg| (*arg).to_string()).collect(),
            fresh,
            runtime,
            piped_stdin: false,
        });
    }
    if rest[0] == "-m" {
        let module = rest
            .get(1)
            .ok_or_else(|| "python -m needs a module".to_string())?
            .to_string();
        return Ok(PythonArguments {
            source: format!("import runpy, sys; sys.argv = {module:?}; runpy.run_module({module:?}, run_name='__main__')"),
            filename: Some(format!("-m {module}")),
            script_args: rest[2..].iter().map(|arg| (*arg).to_string()).collect(),
            fresh,
            runtime,
            piped_stdin: false,
        });
    }
    Ok(PythonArguments {
        source: format!("# staged: {}", rest[0]),
        filename: Some(rest[0].to_string()),
        script_args: rest[1..].iter().map(|arg| (*arg).to_string()).collect(),
        fresh,
        runtime,
        piped_stdin: false,
    })
}

/// Preview cap (8 KiB, §4 P1 `exec.preview_bytes`).
pub const PREVIEW_BYTES: usize = 8_192;

/// Bounded shell rendering of a runtime output (S4: scripts return proper
/// shell results). Long streams spill with a marker; nothing inline is
/// unbounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellResult {
    /// Bounded stdout preview.
    pub stdout: String,
    /// Bounded stderr preview.
    pub stderr: String,
    /// Exit code (host timeout → 124 + `timed_out`).
    pub exit_code: i32,
    /// True when the host timeout fired.
    pub timed_out: bool,
    /// True when output was truncated (full stream in `logs/`).
    pub truncated: bool,
    /// Total stdout bytes before truncation.
    pub total_bytes: usize,
}

/// Render with an 8 KiB preview cap (§4 P1 `exec.preview_bytes=8192`).
#[must_use]
pub fn render_shell_result(
    stdout: &[u8],
    stderr: &[u8],
    exit_code: i32,
    timed_out: bool,
) -> ShellResult {
    let (stdout_preview, truncated_out) = preview(stdout);
    let (stderr_preview, truncated_err) = preview(stderr);
    ShellResult {
        stdout: stdout_preview,
        stderr: stderr_preview,
        exit_code: if timed_out { 124 } else { exit_code },
        timed_out,
        truncated: truncated_out || truncated_err,
        total_bytes: stdout.len(),
    }
}

fn preview(bytes: &[u8]) -> (String, bool) {
    const PREVIEW: usize = PREVIEW_BYTES;
    if bytes.len() <= PREVIEW {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    // Head + tail so tracebacks (at the tail) survive truncation.
    let head = &bytes[..4_096];
    let tail = &bytes[bytes.len() - 4_096..];
    let mut text = String::from_utf8_lossy(head).into_owned();
    text.push_str(&format!("\n…[truncated {} bytes]…\n", bytes.len() - 8_192));
    text.push_str(&String::from_utf8_lossy(tail));
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_script_c_and_m_forms() {
        let parsed = parse_python_args(&["analyze.py", "--fresh"]).unwrap();
        assert_eq!(parsed.filename.as_deref(), Some("analyze.py"));
        assert!(parsed.fresh);
        let inline = parse_python_args(&["-c", "print(1)"]).unwrap();
        assert_eq!(inline.filename.as_deref(), Some("-c"));
        assert!(parse_python_args(&["-i"]).is_err());
        assert!(parse_python_args(&[]).is_err());
    }

    #[test]
    fn timeout_maps_to_124_with_preview() {
        let rendered = render_shell_result(b"partial", b"", 0, true);
        assert_eq!(rendered.exit_code, 124);
        assert!(rendered.timed_out);
        let big = vec![b'x'; 20_000];
        let rendered = render_shell_result(&big, b"", 0, false);
        assert!(rendered.truncated);
        assert!(rendered.stdout.contains("truncated"));
        assert!(rendered.stdout.len() < big.len());
    }
}
