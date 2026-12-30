//! A plain Markdown transcript for a bug report or a follow-up question.
use super::CompletedCommand;
use w11term::diagnostic_text::approval_reply_text;

pub(super) fn parts(entry: &CompletedCommand) -> Option<(&str, &str)> {
    let command = entry.command.as_deref().filter(|text| !text.is_empty())?;
    let output = entry
        .output
        .as_deref()
        .ok()
        .filter(|text| !text.is_empty())?;
    Some((command, output))
}

pub(super) fn transcript(entry: &CompletedCommand) -> Option<String> {
    let (command, output) = parts(entry)?;
    let status = entry.exit_code.map_or_else(
        || "exit status unknown".to_owned(),
        |code| format!("exit {code}"),
    );
    let mut result = String::from("**Command**\n\n");
    block(&mut result, command);
    result.push_str(&format!("\n**Output** ({status})\n\n"));
    block(&mut result, output);
    Some(result)
}

pub(in crate::app) fn block(result: &mut String, text: &str) {
    // A terminal can itself print Markdown. Never let it close a block or
    // introduce an image, link, or heading outside the capture.
    let text = approval_reply_text(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    result.push_str(&fence);
    result.push_str("text\n");
    result.push_str(&text);
    if !text.ends_with('\n') {
        result.push('\n');
    }
    result.push_str(&fence);
    result.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Event, Parser, Tag};
    use std::time::Instant;

    fn sample() -> CompletedCommand {
        CompletedCommand {
            id: 22,
            start_token: None,
            finished_at: Instant::now(),
            timing: Default::default(),
            command: Some("  report --all".into()),
            reported_directory: Some("do-not-include".into()),
            output: Ok("first\r\n\r\n  雪 \n".into()),
            exit_code: Some(17),
        }
    }

    #[test]
    fn command_and_output_keep_spacing_status_and_no_extra_metadata() {
        let mut entry = sample();
        assert_eq!(
            transcript(&entry).unwrap(),
            "**Command**\n\n```text\n  report --all\n```\n\n**Output** (exit 17)\n\n```text\nfirst\n\n  雪 \n```\n"
        );
        entry.exit_code = None;
        assert!(
            transcript(&entry)
                .unwrap()
                .contains("(exit status unknown)")
        );
        entry.output = Err("Unavailable");
        assert!(transcript(&entry).is_none());
        entry.output = Ok(String::new());
        assert!(transcript(&entry).is_none());
        entry.output = Ok("output".into());
        entry.command = None;
        assert!(transcript(&entry).is_none());
    }

    #[test]
    fn remote_fences_and_hidden_controls_cannot_change_the_transcript_structure() {
        let mut entry = sample();
        entry.command = Some("echo\n```\n# title\n```".into());
        entry.output =
            Ok("`````\n![image](https://example.invalid/a)\n~~~\n\u{202e}\x1b[0m".into());
        let report = transcript(&entry).unwrap();
        assert!(!report.contains(['\u{202e}', '\x1b']));
        let mut blocks = 0;
        for event in Parser::new(&report) {
            match event {
                Event::Start(Tag::CodeBlock(_)) => blocks += 1,
                Event::Start(Tag::Heading { .. } | Tag::Image { .. } | Tag::Link { .. }) => {
                    panic!("markup escaped its block")
                }
                _ => {}
            }
        }
        assert_eq!(blocks, 2);
    }
}
