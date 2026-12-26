//! Collects the signing certificates that Google Play shows for Android apps, and builds the table that
//! programs download. The formats are described in `docs/format.md`.

pub mod answers;
pub mod base;
pub mod collect;
pub mod google;
pub mod merge;
pub mod table;
