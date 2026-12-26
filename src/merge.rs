//! Puts the answers of Google Play into the list.

use std::fmt;

use anyhow::{Result, ensure};

use crate::answers::{Answer, Line};
use crate::base::{Base, Signers, format_signers};

/// More changed certificates than this share of the known apps, in percent, are taken for a mistake.
const MAX_CHANGED_PERCENT: usize = 1;
/// So many changes are always possible, however few apps were asked for.
const MIN_CHANGED_LIMIT: usize = 20;
/// The same for apps without readable certificates. All apps had some when this was written.
const MAX_UNREADABLE_PERCENT: usize = 1;

/// How to merge.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// An app that isn't in the list yet needs so many installations.
    pub min_installs: u64,
    /// Whether to replace the certificates of known apps. Otherwise they are only reported.
    pub accept_changes: bool,
}

/// An app whose certificates aren't those in the list anymore.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    /// Name of the package.
    pub package: String,
    /// What the list has.
    pub old: Signers,
    /// What Google Play shows.
    pub new: Signers,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (old, new) = (format_signers(&self.old), format_signers(&self.new));
        write!(f, "{}\t{old}\t{new}", self.package)
    }
}

/// What came out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Report {
    /// New apps in the list.
    pub added: usize,
    /// Known apps with the same certificates.
    pub same: usize,
    /// Known apps with other certificates.
    pub changed: Vec<Change>,
    /// Known apps that Google Play doesn't have anymore. They stay in the list.
    pub gone: usize,
    /// Apps with too few installations for the list.
    pub small: usize,
    /// Apps without readable certificates.
    pub unreadable: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} added, {} same, {} changed, {} gone from Google Play, {} with too few installations, \
             {} unreadable",
            self.added,
            self.same,
            self.changed.len(),
            self.gone,
            self.small,
            self.unreadable
        )
    }
}

/// Adds new apps to the list and compares the known ones.
///
/// # Errors
///
/// If so many certificates are unreadable or changed that the answers are probably wrong. The list may be
/// changed then, so don't save it.
pub fn merge(base: &mut Base, answers: Vec<Line>, options: Options) -> Result<Report> {
    let mut report = Report::default();
    let mut found = 0;
    for Line { package, answer } in answers {
        let known = base.0.get_mut(&package);
        match (answer, known) {
            (Answer::Missing, Some(_)) => report.gone += 1,
            (Answer::Missing, None) => {}
            (Answer::Unreadable, _) => report.unreadable += 1,
            (Answer::Found { signers, .. }, Some(known)) => {
                found += 1;
                if *known == signers {
                    report.same += 1;
                    continue;
                }
                let old = known.clone();
                if options.accept_changes {
                    known.clone_from(&signers);
                }
                report.changed.push(Change {
                    package,
                    old,
                    new: signers,
                });
            }
            (Answer::Found { installs, signers }, None) => {
                found += 1;
                if installs < options.min_installs {
                    report.small += 1;
                } else {
                    base.0.insert(package, signers);
                    report.added += 1;
                }
            }
        }
    }

    ensure!(
        report.unreadable * 100 <= (found + report.unreadable) * MAX_UNREADABLE_PERCENT,
        "{} of {} apps have no readable certificates, so Google has probably changed the format",
        report.unreadable,
        found + report.unreadable
    );
    let compared = report.same + report.changed.len();
    let limit = MIN_CHANGED_LIMIT.max(compared * MAX_CHANGED_PERCENT / 100);
    ensure!(
        report.changed.len() <= limit,
        "{} of {compared} known apps have other certificates, more than the limit of {limit}",
        report.changed.len()
    );
    report.changed.sort_by(|a, b| a.package.cmp(&b.package));
    Ok(report)
}
