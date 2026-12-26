use android_app_signers::answers::{Answer, Line, parse};
use android_app_signers::base::{Base, Fingerprint, Signers};
use android_app_signers::merge::{Options, Report, merge};

const OPTIONS: Options = Options {
    min_installs: 10_000,
    accept_changes: false,
};

fn signers(byte: u8) -> Signers {
    [Fingerprint([byte; 32])].into()
}

fn found(package: impl Into<String>, installs: u64, signer: u8) -> Line {
    let signers = signers(signer);
    Line {
        package: package.into(),
        answer: Answer::Found { installs, signers },
    }
}

fn line(package: impl Into<String>, answer: Answer) -> Line {
    Line {
        package: package.into(),
        answer,
    }
}

fn base(count: usize) -> Base {
    Base(
        (0..count)
            .map(|n| (format!("com.example.app{n}"), signers(1)))
            .collect(),
    )
}

#[test]
fn new_apps_need_enough_installations_and_known_ones_stay() {
    let mut base = base(3);
    let answers = vec![
        found("com.example.app0", 5, 1),
        line("com.example.app1", Answer::Missing),
        found("com.example.big", 10_000, 2),
        found("com.example.small", 9_999, 2),
        line("com.example.nothing", Answer::Missing),
    ];
    let report = merge(&mut base, answers, OPTIONS).unwrap();
    let expected = Report {
        added: 1,
        same: 1,
        gone: 1,
        small: 1,
        ..Report::default()
    };
    assert_eq!(report, expected);
    let names: Vec<_> = base.0.keys().map(String::as_str).collect();
    let expected = [
        "com.example.app0",
        "com.example.app1",
        "com.example.app2",
        "com.example.big",
    ];
    assert_eq!(names, expected);
    assert_eq!(base.0["com.example.big"], signers(2));
}

#[test]
fn a_changed_certificate_is_only_reported_until_it_is_accepted() {
    let answers = vec![found("com.example.app1", 0, 7)];
    let mut list = base(2);
    let report = merge(&mut list, answers.clone(), OPTIONS).unwrap();
    assert_eq!(list, base(2));
    let expected = format!("com.example.app1\t{}\t{}", "01".repeat(32), "07".repeat(32));
    assert_eq!(report.changed[0].to_string(), expected);

    let options = Options {
        accept_changes: true,
        ..OPTIONS
    };
    assert_eq!(merge(&mut list, answers, options).unwrap(), report);
    assert_eq!(list.0["com.example.app1"], signers(7));
}

#[test]
fn too_many_changes_are_an_error() {
    let answers = |changed: usize, all: usize| -> Vec<Line> {
        let signer = |n| if n < changed { 7 } else { 1 };
        (0..all)
            .map(|n| found(format!("com.example.app{n}"), 0, signer(n)))
            .collect()
    };
    for (changed, all, is_fine) in [
        (20, 20, true),
        (21, 21, false),
        (30, 3000, true),
        (31, 3000, false),
    ] {
        let result = merge(&mut base(all), answers(changed, all), OPTIONS);
        assert_eq!(result.is_ok(), is_fine, "{changed} of {all}: {result:?}");
    }
}

#[test]
fn unreadable_certificates_are_an_error_unless_they_are_rare() {
    for (unreadable, is_fine) in [(1, true), (2, false)] {
        let mut answers = vec![line("com.example.odd", Answer::Unreadable); unreadable];
        answers.extend((0..100 - unreadable).map(|n| found(format!("com.example.app{n}"), 0, 1)));
        let result = merge(&mut base(100), answers, OPTIONS);
        assert_eq!(result.is_ok(), is_fine, "{unreadable}: {result:?}");
    }
}

#[test]
fn answers_are_read_back_without_an_unfinished_line() {
    let lines = [
        found("com.example.one", 5_000_000_000, 1),
        line("com.example.two", Answer::Missing),
        line("com.example.three", Answer::Unreadable),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(parse(&text).unwrap(), lines);
    assert_eq!(
        parse(&format!("{text}com.example.four\tfou")).unwrap(),
        lines
    );
    assert_eq!(parse("com.example.four\tmissing").unwrap(), []);
}

#[test]
fn malformed_answers_are_an_error() {
    let good = "ab".repeat(32);
    for text in [
        "com.example.one\n".to_owned(),
        "com.example.one\tgone\n".to_owned(),
        format!("com.example.one\tfound\t-1\t{good}\n"),
        "com.example.one\tfound\t1\t\n".to_owned(),
        format!("a b\tfound\t1\t{good}\n"),
    ] {
        assert!(parse(&text).is_err(), "{text:?}");
    }
}
