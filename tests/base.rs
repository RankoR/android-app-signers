use std::fs;

use android_app_signers::base::{Base, Fingerprint, format_signers, is_package, parse_signers};
use tempfile::tempdir;

fn base(apps: &[(&str, &[u8])]) -> Base {
    let signers = |bytes: &[u8]| bytes.iter().map(|byte| Fingerprint([*byte; 32])).collect();
    let apps = apps
        .iter()
        .map(|(name, bytes)| ((*name).to_owned(), signers(bytes)));
    Base(apps.collect())
}

#[test]
fn a_saved_list_is_read_back() {
    let directory = tempdir().unwrap();
    let base = base(&[("com.example.one", &[1]), ("com.example.two", &[3, 2])]);
    base.save(directory.path()).unwrap();
    assert_eq!(Base::load(directory.path()).unwrap(), base);
    // SHA-256 of the name begins with d1.
    let text = fs::read_to_string(directory.path().join("d1.tsv")).unwrap();
    assert_eq!(text, format!("com.example.one\t{}\n", "01".repeat(32)));
}

#[test]
fn files_without_changes_are_not_written_again() {
    let directory = tempdir().unwrap();
    let mut base = base(&[("com.example.one", &[1])]);
    base.save(directory.path()).unwrap();
    let path = directory.path().join("d1.tsv");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    base.save(directory.path()).unwrap();
    base.0.insert(
        "com.example.two".into(),
        parse_signers(&"02".repeat(32)).unwrap(),
    );
    base.save(directory.path()).unwrap();
    assert_eq!(Base::load(directory.path()).unwrap(), base);
}

#[test]
fn malformed_files_are_refused() {
    let good = "ab".repeat(32);
    let cases = [
        ("d1.tsv", String::new(), "no end"),
        ("d1.tsv", format!("com.example.one\t{good}"), "no end"),
        ("d1.tsv", "com.example.one\n".into(), "no tab"),
        ("d1.tsv", "com.example.one\t\n".into(), "not a SHA-256"),
        (
            "d1.tsv",
            format!("com.example.one\t{}\n", good.to_uppercase()),
            "not a SHA-256",
        ),
        (
            "d1.tsv",
            format!("com.example.one\t{good},{good}\n"),
            "repeat",
        ),
        (
            "d1.tsv",
            format!("com.example.one\t{good}\ncom.example.one\t{good}\n"),
            "repeated",
        ),
        (
            "d1.tsv",
            format!("com example\t{good}\n"),
            "not a package name",
        ),
        (
            "00.tsv",
            format!("com.example.one\t{good}\n"),
            "belongs to d1.tsv",
        ),
        (
            "notes.txt",
            format!("com.example.one\t{good}\n"),
            "belongs to d1.tsv",
        ),
    ];
    for (name, text, message) in cases {
        let directory = tempdir().unwrap();
        fs::write(directory.path().join(name), &text).unwrap();
        let error = format!("{:#}", Base::load(directory.path()).unwrap_err());
        assert!(error.contains(message), "{text:?}: {error}");
    }
}

#[test]
fn certificates_are_sorted_and_lowercase() {
    let text = format!("{},{}", "0a".repeat(32), "f1".repeat(32));
    assert_eq!(format_signers(&parse_signers(&text).unwrap()), text);
    let reversed = format!("{},{}", "f1".repeat(32), "0a".repeat(32));
    for text in [
        "",
        "ab",
        &"é".repeat(32),
        &format!("+{}", "a".repeat(63)),
        &reversed,
    ] {
        assert!(parse_signers(text).is_err(), "{text:?}");
    }
}

#[test]
fn package_names_have_only_harmless_characters() {
    for name in ["a.A.A.A", "com.example.app_2"] {
        assert!(is_package(name), "{name:?}");
    }
    for name in [
        "",
        "a\tb",
        "a\nb",
        "a/b",
        "a b",
        "ä.b",
        "`a`",
        &"a".repeat(256),
    ] {
        assert!(!is_package(name), "{name:?}");
    }
}
