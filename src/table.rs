//! The table that programs download. `docs/format.md` describes it.

use anyhow::{Context as _, Result, ensure};

use crate::base::{Base, Fingerprint, Signers, hash};

const MAGIC: &[u8; 8] = b"APPSIGN\0";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 32;
const NAME_LEN: usize = 16;
const SIGNER_LEN: usize = 32;

/// Length of the Ed25519 signature that follows the table in a release.
pub const SIGNATURE_LEN: usize = 64;

type Name = [u8; NAME_LEN];

fn name_of(package: &str) -> Name {
    let mut name = [0; NAME_LEN];
    name.copy_from_slice(&hash(package)[..NAME_LEN]);
    name
}

/// Builds the table without its signature. `created` is in seconds since 1970.
///
/// # Errors
///
/// If two names have the same hash or if there are too many apps.
pub fn build(base: &Base, created: u64) -> Result<Vec<u8>> {
    let mut names: Vec<_> = base.0.keys().map(|package| name_of(package)).collect();
    names.sort_unstable();
    ensure!(
        names.is_sorted_by(|a, b| a < b),
        "two package names have the same hash"
    );

    let records = base.0.iter().flat_map(|(package, signers)| {
        let name = name_of(package);
        signers.iter().map(move |signer| (name, *signer))
    });
    let mut records: Vec<(Name, Fingerprint)> = records.collect();
    records.sort_unstable();
    let count = u32::try_from(records.len()).context("too many apps")?;

    let mut table = Vec::with_capacity(HEADER_LEN + records.len() * (NAME_LEN + SIGNER_LEN));
    table.extend(MAGIC);
    table.extend(VERSION.to_be_bytes());
    table.extend(count.to_be_bytes());
    table.extend(created.to_be_bytes());
    table.resize(HEADER_LEN, 0);
    table.extend(records.iter().flat_map(|(name, _)| name));
    table.extend(records.iter().flat_map(|(_, signer)| signer.0));
    Ok(table)
}

/// Reads a table. It is the reference for programs that use one, and checks what [`build`] returned.
#[derive(Debug)]
pub struct Table<'a> {
    names: &'a [Name],
    signers: &'a [[u8; SIGNER_LEN]],
}

impl<'a> Table<'a> {
    /// Takes a table without its signature.
    ///
    /// # Errors
    ///
    /// If the header is another one or if the length doesn't match it.
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let (header, records) = bytes
            .split_at_checked(HEADER_LEN)
            .context("the table has no header")?;
        ensure!(header.starts_with(MAGIC), "this is not a table of signers");
        let number =
            |at: usize| -> Result<u32> { Ok(u32::from_be_bytes(header[at..at + 4].try_into()?)) };
        ensure!(number(8)? == VERSION, "the version is unknown");
        let count = usize::try_from(number(12)?)?;
        let names_len = count.checked_mul(NAME_LEN).context("too many apps")?;
        let (names, signers) = records
            .split_at_checked(names_len)
            .context("the table is too short")?;
        let (names, _) = names.as_chunks();
        let (signers, rest) = signers.as_chunks();
        ensure!(
            signers.len() == count && rest.is_empty(),
            "the length of the table doesn't match its header"
        );
        Ok(Self { names, signers })
    }

    /// The certificates of an app. They are empty if the table doesn't have it.
    #[must_use]
    pub fn find(&self, package: &str) -> Signers {
        let name = name_of(package);
        let start = self.names.partition_point(|other| *other < name);
        let same = self.names[start..]
            .iter()
            .take_while(|other| **other == name);
        let end = start + same.count();
        let signers = self.signers[start..end].iter().copied();
        signers.map(Fingerprint).collect()
    }
}
