//! Parser for `sched` command arguments.

use crate::error::TalkError;
use crate::scheduler::schedule::ScheduleKind;

/// Parsed `sched` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedCommand {
    Add {
        kind: ScheduleKind,
        expression: String,
        target: String,
        model: Option<String>,
        timezone: Option<String>,
        overlap: Option<String>,
        missed: Option<String>,
    },
    List {
        all: bool,
    },
    Show {
        id: String,
    },
    Cancel {
        id: Option<String>,
        all: bool,
        running: bool,
    },
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
}

/// Split command text with quote support.
pub fn tokenize(input: &str) -> Result<Vec<String>, TalkError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        if let Some(mark) = quote {
            if ch == mark {
                quote = None;
            } else {
                current.push(ch);
            }
            in_token = true;
            continue;
        }
        match ch {
            '"' | '\'' => {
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
        return Err(TalkError::Schedule("unclosed quote in sched command".into()));
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

pub fn parse(input: &str) -> Result<SchedCommand, TalkError> {
    let tokens = tokenize(input)?;
    let Some(first) = tokens.first() else {
        return Err(TalkError::Schedule(
            "usage: sched add|list|show|cancel|enable|disable ...".into(),
        ));
    };
    match first.as_str() {
        "add" => parse_add(&tokens[1..]),
        "list" => {
            let mut all = false;
            for token in &tokens[1..] {
                match token.as_str() {
                    "--all" | "-a" => all = true,
                    other => {
                        return Err(TalkError::Schedule(format!(
                            "unknown sched list argument `{other}`"
                        )))
                    }
                }
            }
            Ok(SchedCommand::List { all })
        }
        "show" => {
            if tokens.len() != 2 {
                return Err(TalkError::Schedule("usage: sched show SCHED_ID".into()));
            }
            Ok(SchedCommand::Show {
                id: tokens[1].clone(),
            })
        }
        "cancel" => {
            let mut id = None;
            let mut all = false;
            let mut running = false;
            for token in &tokens[1..] {
                match token.as_str() {
                    "--all" => all = true,
                    "--running" => running = true,
                    other if other.starts_with('-') => {
                        return Err(TalkError::Schedule(format!(
                            "unknown sched cancel argument `{other}`"
                        )))
                    }
                    other => {
                        if id.is_some() {
                            return Err(TalkError::Schedule(
                                "sched cancel accepts one schedule ID".into(),
                            ));
                        }
                        id = Some(other.to_string());
                    }
                }
            }
            if all && id.is_some() {
                return Err(TalkError::Schedule(
                    "sched cancel takes either SCHED_ID or --all".into(),
                ));
            }
            if !all && id.is_none() {
                return Err(TalkError::Schedule(
                    "usage: sched cancel SCHED_ID [--running] | sched cancel --all".into(),
                ));
            }
            Ok(SchedCommand::Cancel { id, all, running })
        }
        "enable" | "disable" => {
            if tokens.len() != 2 {
                return Err(TalkError::Schedule(format!(
                    "usage: sched {} SCHED_ID",
                    first
                )));
            }
            Ok(if first == "enable" {
                SchedCommand::Enable {
                    id: tokens[1].clone(),
                }
            } else {
                SchedCommand::Disable {
                    id: tokens[1].clone(),
                }
            })
        }
        other => Err(TalkError::Schedule(format!(
            "unknown sched command `{other}`; use add, list, show, cancel, enable, disable"
        ))),
    }
}

fn parse_add(tokens: &[String]) -> Result<SchedCommand, TalkError> {
    if tokens.len() < 3 {
        return Err(TalkError::Schedule(
            "usage: sched add cron \"EXPR\" PATH | sched add at \"DATETIME\" PATH | sched add in DURATION PATH".into(),
        ));
    }
    let kind = ScheduleKind::parse(&tokens[0])
        .ok_or_else(|| TalkError::Schedule(format!("unknown schedule kind `{}`", tokens[0])))?;
    let expression = tokens[1].clone();
    let target = tokens[2].clone();
    let mut model = None;
    let mut timezone = None;
    let mut overlap = None;
    let mut missed = None;
    let mut index = 3usize;
    while index < tokens.len() {
        let flag = tokens[index].as_str();
        index += 1;
        let Some(value) = tokens.get(index).cloned() else {
            return Err(TalkError::Schedule(format!(
                "sched add option `{flag}` needs a value"
            )));
        };
        match flag {
            "--model" | "-m" => model = Some(value),
            "--timezone" | "-z" => timezone = Some(value),
            "--overlap" => overlap = Some(value),
            "--missed" => missed = Some(value),
            other => {
                return Err(TalkError::Schedule(format!(
                    "unknown sched add option `{other}`"
                )))
            }
        }
        index += 1;
    }
    Ok(SchedCommand::Add {
        kind,
        expression,
        target,
        model,
        timezone,
        overlap,
        missed,
    })
}
