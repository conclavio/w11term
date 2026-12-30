use super::*;

#[test]
#[ignore = "reuses an oversized submitted question across input limit changes"]
fn native_reuse_large_submitted_question_after_raising_the_limit() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let question = format!(
        "Look for spikes {} 雪 end-of-sample",
        "x".repeat(300 * 1024)
    );
    fs::write(dir.join("question.txt"), &question).unwrap();
    let approved = dir.join("approved-0");
    drive_approved_reviews_with_limit(
        dir,
        "large-question-analysis-ui.ps1",
        ["Large question received"],
        384 * 1024,
        move |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[1]["content"], "short sample");
            assert!(messages[2]["content"].as_str() == Some(&question));
            let instructions = messages[0]["content"].as_str().unwrap().len();
            let context = "short sample".len() + question.len();
            assert_eq!(
                fs::read_to_string(&approved).unwrap(),
                format!(
                    "{} bytes of message text · {context} context · {instructions} instructions",
                    instructions + context
                )
            );
        },
    );
}
