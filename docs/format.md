# Formats

## The list

`signers/` is the source of everything else. It has a file for each value of the first byte of SHA-256 of the package name, from `00.tsv` to `ff.tsv`. Each line is an app: the package name, a tab, and SHA-256 of the signing certificate in lowercase hexadecimal.

```text
com.example.app	43238d512c1e5eb2d6569f4a3afbf5523418b82e0a3ed1552770abb9a9c9ccab
```

If Google Play shows several certificates, commas separate them. Lines are sorted by the package name, and certificates by their value. `signers check` accepts nothing else.

## The table

`signers.bin` in a release has the same content for programs. All numbers are unsigned and big-endian.

| Offset | Length | Content |
| --- | --- | --- |
| 0 | 8 | `APPSIGN` and a zero byte |
| 8 | 4 | Version of the format, 1 |
| 12 | 4 | Number of records, `n` |
| 16 | 8 | Time when the table was built, in seconds since 1970 |
| 24 | 8 | Zeros. Ignore them |
| 32 | 16 × `n` | For each record, the first 16 bytes of SHA-256 of the package name |
| 32 + 16 × `n` | 32 × `n` | For each record, SHA-256 of the certificate, in the same order |
| 32 + 48 × `n` | 64 | Ed25519 signature of everything before it |

The records are sorted, so a binary search finds an app with about 20 short reads, and the file doesn't have to be loaded. An app with several certificates has several records, one after another. [`src/table.rs`](../src/table.rs) is a complete reader.

A program that downloads the table should

1. limit the size of the download,
2. verify the signature with the key that it was built with, before it reads anything else,
3. check that the version is known and that the length matches the number of records,
4. refuse a table that is older than the one it has,
5. replace the old file only after that.

A change that breaks existing readers gets another version and another file name.

## How to compare

Take the certificates from the APK after verifying its signature, not from what a store says about it.

- The app is not in the table: nothing is known about it. That is not a sign of a fake.
- One of the certificates in the table is that of the signer: they match. If there are several, Google Play has variants with different ones, and each is fine.
- One of them is a past signer in the proof of rotation of the APK: they match too. Google Play shows the oldest certificate of an app that has changed its key, while new Android versions see the newest. Without this rule, the original apps of WhatsApp and Instagram would be refused.
- Neither: somebody else has signed the APK. This can be a fake. It can also be a build for another store, or from F-Droid, which signs most apps with its own keys. The table can be outdated too, so ask Google Play before a final answer if you can.
