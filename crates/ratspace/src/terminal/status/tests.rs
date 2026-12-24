use super::*;
use crate::terminal::Terminal;

#[test]
fn split_sequences_preserve_text_and_reply_order() {
    let mut term = Terminal::new(80, 24).unwrap();
    let data = b"abc\x1b]7501;state=working:progress=37:msg=QnVpbGQ\x1b\\def\x1b]7501;?\x07\x1b[6n";
    for byte in &data[..data.len() - 5] {
        assert!(term.process_output(&[*byte]).unwrap().is_empty());
    }
    let replies = term.process_output(&data[data.len() - 5..]).unwrap();
    assert_eq!(replies, b"\x1b]7501;?\x1b\\\x1b[1;7R");
    let report = term.statuses.indicator().unwrap();
    assert_eq!(report.progress, Some(37));
    assert_eq!(report.message.as_deref(), Some("Build"));
}

#[test]
fn child_status_inherits_app_and_clears_only_its_branch() {
    let mut statuses = Statuses::default();
    for body in [
        "state=idle:app=cargo",
        "state=working:id=build:app=rustc",
        "state=error:id=builder",
        "state=blocked:id=build/tests:kind=permission",
    ] {
        statuses.scan(format!("\x1b]7501;{body}\x07").as_bytes());
    }
    let blocked = statuses.indicator().unwrap();
    assert_eq!(blocked.kind, Some(Kind::Permission));
    assert_eq!(statuses.records().last().unwrap().1, Some("rustc"));
    statuses.scan(b"\x1b]7501;state=clear:id=build\x07");
    assert_eq!(statuses.records.len(), 2);
    let error = statuses.indicator().unwrap();
    assert_eq!(error.state, State::Error);
    assert_eq!(statuses.records().last().unwrap().1, Some("cargo"));
    statuses.scan(b"\x1b]7501;state=clear\x07");
    assert!(statuses.records.is_empty());
}

#[test]
fn prompt_clears_transient_work_and_reset_restores_legacy_progress() {
    let mut statuses = Statuses::default();
    statuses.scan(b"\x1b]9;4;1;0\x07");
    assert_eq!(statuses.indicator().unwrap().progress, Some(0));
    statuses.scan(b"\x1b]7501;state=done\x07\x1b]7501;state=blocked:id=sub\x07\x1b]9;4;0;\x07");
    assert_eq!(statuses.indicator().unwrap().state, State::Blocked);
    statuses.scan(b"\x1b]133;A;cl=m\x1b\\");
    assert_eq!(statuses.indicator().unwrap().state, State::Done);
    statuses.scan(b"\x1bc\x1b]9;4;3;\x07");
    assert_eq!(statuses.indicator().unwrap().state, State::Working);
    statuses.scan(b"\x1b]9;4;0;\x07");
    assert!(statuses.records.is_empty());
}

#[test]
fn reject_invalid_reports_without_overwriting_existing_records() {
    let mut statuses = Statuses::default();
    statuses.scan(b"\x1b]7501;state=working\x07");
    for bad in [
        "state=clear:id=foo//bar",
        "state=clear:id=foo bar",
        "state=done:msg=YQo=",
        "state=done:title=1",
        "state=clear:msg=!!!",
        "state=clear:title=bad text",
        "state=clear:id=a/b/c/d/e/f/g/h/i",
        "state=done:msg=/w==",
        "state=unknown",
        "state=done:msg=QUJD:msg=AAAA",
        &format!("state=clear:unknown={}", "x".repeat(4096)),
    ] {
        statuses.scan(format!("\x1b]7501;{bad}\x07").as_bytes());
        assert_eq!(statuses.indicator().unwrap().state, State::Working);
    }
    for i in 0..MAX_RECORDS {
        statuses.scan(format!("\x1b]7501;state=done:id={i}\x07").as_bytes());
    }
    assert_eq!(statuses.records.len(), MAX_RECORDS);
    assert_eq!(statuses.indicator().unwrap().state, State::Done);
}

#[test]
fn explicit_clear_restores_progress_and_invalid_ids_cannot_clear_root() {
    let mut statuses = Statuses::default();
    assert!(statuses.report(Report::new(State::Error)));
    assert!(!statuses.report(Report::new(State::Error)));
    statuses.scan(b"\x1b]7501;state=clear:id=\xff\x07\x1b]9;4;1;20\x07");
    assert_eq!(statuses.indicator().unwrap().state, State::Error);
    assert!(statuses.report(Report::new(State::Clear)));
    statuses.scan(b"\x1b]9;4;1;20\x07");
    assert_eq!(statuses.indicator().unwrap().progress, Some(20));
}

#[test]
fn indicator_tracks_replacement_and_priority_changes() {
    let mut statuses = Statuses::default();
    statuses.scan(b"\x1b]7501;state=working:progress=61\x07\x1b]7501;state=error:id=lint\x07");
    assert_eq!(statuses.indicator().unwrap().state, State::Error);
    statuses.scan(b"\x1b]7501;state=done:id=lint\x07");
    assert_eq!(statuses.indicator().unwrap().progress, Some(61));
    statuses.scan(b"\x1b]133;A\x07");
    assert_eq!(statuses.indicator().unwrap().state, State::Done);
    statuses.scan(b"\x1bc");
    assert!(statuses.indicator().is_none());
}
