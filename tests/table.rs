use std::collections::BTreeSet;

use android_app_signers::base::{Base, Fingerprint, Signers, hash};
use android_app_signers::table::{Table, build};

fn signers(bytes: &[u8]) -> Signers {
    bytes.iter().map(|byte| Fingerprint([*byte; 32])).collect()
}

fn base() -> Base {
    let apps = (0..200_u8).map(|n| (format!("com.example.app{n}"), signers(&[n])));
    let mut base = Base(apps.collect());
    base.0.insert("com.example.two".into(), signers(&[9, 4]));
    base
}

#[test]
fn every_app_is_found_with_all_its_certificates() {
    let base = base();
    let table = build(&base, 1).unwrap();
    let table = Table::parse(&table).unwrap();
    for (package, signers) in &base.0 {
        assert_eq!(table.find(package), *signers, "{package}");
    }
    assert_eq!(table.find("com.example.unknown"), BTreeSet::new());
    assert_eq!(table.find(""), BTreeSet::new());
}

#[test]
fn the_layout_is_the_documented_one() {
    let base = Base([("com.example.two".to_owned(), signers(&[9, 4]))].into());
    let table = build(&base, 0x0102_0304_0506).unwrap();
    let name = &hash("com.example.two")[..16];
    let mut expected = b"APPSIGN\0\0\0\0\x01\0\0\0\x02\0\0\x01\x02\x03\x04\x05\x06".to_vec();
    expected.extend([0; 8]);
    expected.extend([name, name].concat());
    expected.extend([[4; 32], [9; 32]].concat());
    assert_eq!(table, expected);
}

#[test]
fn damaged_tables_are_refused() {
    let table = build(&base(), 1).unwrap();
    let change = |at: usize, byte: u8| {
        let mut table = table.clone();
        table[at] = byte;
        table
    };
    let longer = [&table[..], &[0]].concat();
    let cases = [
        (Vec::new(), "no header"),
        (table[..31].to_vec(), "no header"),
        (change(0, b'a'), "not a table"),
        (change(11, 2), "version"),
        (change(15, 1), "length"),
        (change(12, 0xff), "too short"),
        (table[..table.len() - 1].to_vec(), "length"),
        (longer, "length"),
    ];
    for (table, message) in cases {
        let error = Table::parse(&table).unwrap_err().to_string();
        assert!(error.contains(message), "{message}: {error}");
    }
}
