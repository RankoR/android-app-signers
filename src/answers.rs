//! What Google Play answered about each app, in a text file with an app in each line. A long run appends
//! to it, so the next one can continue.

use std::fmt;

use anyhow::{Context as _, Result, bail, ensure};

use crate::base::{Signers, format_signers, is_package, parse_signers};

/// What Google Play says about an app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer {
    /// It has the app and shows its certificates.
    Found {
        /// Lower bound of the number of installations, 0 if Google doesn't name one.
        installs: u64,
        /// At least one certificate.
        signers: Signers,
    },
    /// It doesn't have the app, at least not in the country that was asked.
    Missing,
    /// It has the app, but the certificates can't be read. All apps have some, so this means that Google
    /// has changed the format.
    Unreadable,
}

/// The answer about an app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    /// Name of the package.
    pub package: String,
    /// What Google Play says about it.
    pub answer: Answer,
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\t", self.package)?;
        match &self.answer {
            Answer::Found { installs, signers } => {
                write!(f, "found\t{installs}\t{}", format_signers(signers))
            }
            Answer::Missing => f.write_str("missing"),
            Answer::Unreadable => f.write_str("unreadable"),
        }
    }
}

/// Reads the complete lines of a file. A last line without an end is ignored, because the run that wrote
/// it was interrupted.
///
/// # Errors
///
/// If a complete line is malformed.
pub fn parse(text: &str) -> Result<Vec<Line>> {
    let complete = &text[..text.rfind('\n').map_or(0, |end| end + 1)];
    let lines = complete.lines().enumerate();
    lines
        .map(|(index, line)| parse_line(line).with_context(|| format!("line {}", index + 1)))
        .collect()
}

fn parse_line(line: &str) -> Result<Line> {
    let fields: Vec<_> = line.split('\t').collect();
    let (package, answer) = match fields[..] {
        [package, "found", installs, signers] => {
            let installs = installs.parse().context("the installations")?;
            let signers = parse_signers(signers)?;
            (package, Answer::Found { installs, signers })
        }
        [package, "missing"] => (package, Answer::Missing),
        [package, "unreadable"] => (package, Answer::Unreadable),
        _ => bail!("{line:?} is not an answer"),
    };
    ensure!(is_package(package), "{package:?} is not a package name");
    Ok(Line {
        package: package.to_owned(),
        answer,
    })
}
