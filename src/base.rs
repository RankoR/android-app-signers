//! The list of apps in `signers/`: 256 text files with an app in each line.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context as _, Result, bail, ensure};
use sha2::{Digest as _, Sha256};

/// Google allows names of up to 150 characters now. Some older ones may be longer.
const MAX_PACKAGE_LEN: usize = 255;

/// SHA-256 of a signing certificate.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Fingerprint(pub [u8; 32]);

impl FromStr for Fingerprint {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        ensure!(
            text.len() == 64 && text.bytes().all(is_hex),
            "{text:?} is not a SHA-256 in lowercase hexadecimal"
        );
        let mut digest = [0; 32];
        for (index, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[2 * index..2 * index + 2], 16)?;
        }
        Ok(Self(digest))
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// The certificates of an app. An app has several if Google Play delivers variants with different ones,
/// and each of them is valid.
pub type Signers = BTreeSet<Fingerprint>;

/// Reads certificates with commas between them.
///
/// # Errors
///
/// If one is malformed or repeated, if they aren't sorted, or if there is none.
pub fn parse_signers(text: &str) -> Result<Signers> {
    let list: Vec<Fingerprint> = text.split(',').map(str::parse).collect::<Result<_>>()?;
    ensure!(
        list.is_sorted_by(|a, b| a < b),
        "the certificates are not sorted or repeat"
    );
    Ok(list.into_iter().collect())
}

/// Writes certificates with commas between them.
#[must_use]
pub fn format_signers(signers: &Signers) -> String {
    let list: Vec<_> = signers.iter().map(ToString::to_string).collect();
    list.join(",")
}

/// Whether this can be the name of a package. The names come from Google and get into files and reports, so
/// nothing else is let through.
#[must_use]
pub fn is_package(name: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_');
    !name.is_empty() && name.len() <= MAX_PACKAGE_LEN && name.bytes().all(is_allowed)
}

/// SHA-256 of a package name. It decides about the file and the place in the table.
#[must_use]
pub fn hash(package: &str) -> [u8; 32] {
    Sha256::digest(package.as_bytes()).into()
}

fn file_name(package: &str) -> String {
    format!("{:02x}.tsv", hash(package)[0])
}

/// All apps with their certificates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Base(pub BTreeMap<String, Signers>);

impl Base {
    /// Reads all files of a directory and checks them strictly. An empty directory is an empty list.
    ///
    /// # Errors
    ///
    /// If a file can't be read, has another name than expected, or has a malformed, repeated, or misplaced
    /// line.
    pub fn load(directory: &Path) -> Result<Self> {
        let mut apps = BTreeMap::new();
        let entries =
            fs::read_dir(directory).with_context(|| format!("read {}", directory.display()))?;
        for entry in entries {
            let path = entry?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            let name = name.with_context(|| format!("unexpected file {}", path.display()))?;
            let text =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            parse_file(name, &text, &mut apps).with_context(|| path.display().to_string())?;
        }
        Ok(Self(apps))
    }

    /// Writes all files. A file whose content stays the same isn't touched.
    ///
    /// # Errors
    ///
    /// If a file can't be written.
    pub fn save(&self, directory: &Path) -> Result<()> {
        let mut files: BTreeMap<String, String> = BTreeMap::new();
        for (package, signers) in &self.0 {
            let text = files.entry(file_name(package)).or_default();
            writeln!(text, "{package}\t{}", format_signers(signers))?;
        }
        fs::create_dir_all(directory)?;
        for (name, text) in files {
            let path = directory.join(name);
            if fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
                continue;
            }
            fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
        }
        Ok(())
    }
}

fn parse_file(name: &str, text: &str, apps: &mut BTreeMap<String, Signers>) -> Result<()> {
    ensure!(text.ends_with('\n'), "the last line has no end");
    let mut previous = "";
    for (index, line) in text.lines().enumerate() {
        let (package, signers) = parse_line(line).with_context(|| format!("line {}", index + 1))?;
        if file_name(package) != name {
            bail!("{package} belongs to {}", file_name(package));
        }
        ensure!(previous < package, "{package} is repeated or not sorted");
        previous = package;
        apps.insert(package.to_owned(), signers);
    }
    Ok(())
}

fn parse_line(line: &str) -> Result<(&str, Signers)> {
    let (package, signers) = line.split_once('\t').context("there is no tab")?;
    ensure!(is_package(package), "{package:?} is not a package name");
    Ok((package, parse_signers(signers)?))
}
