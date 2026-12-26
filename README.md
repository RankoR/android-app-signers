# android-app-signers

The certificates that sign Android apps on Google Play, as a file that works offline. With it, a program can tell whether an APK from another place is signed by the same developer as on Google Play.

This project isn't affiliated with Google.

## Use

The newest table is always at this address:

```text
https://github.com/RankoR/android-app-signers/releases/latest/download/signers.bin
```

[Formats](docs/format.md) describes it, and says how to compare an APK with it correctly. That is less obvious than it looks, because apps can change their keys.

To look up a single app, search in the directory [`signers`](signers):

```sh
grep --no-filename --perl-regexp '^org\.videolan\.vlc\t' signers/*.tsv
```

The last 64 bytes of the table are an Ed25519 signature. The key is in [`signers.pub.pem`](signers.pub.pem):

```sh
head --bytes=-64 signers.bin > table
tail --bytes=64 signers.bin > signature
openssl pkeyutl -verify -rawin -pubin -inkey signers.pub.pem -in table -sigfile signature
```

## What is in it

- Apps with at least 10,000 installations on Google Play. Apps that have been removed from Google Play stay in the list.
- What Google Play said when the app was added. A certificate that changes later is replaced only after a review.

A match shows who signed the APK. It doesn't show that the version is current, or that the app is harmless.

## How it is made

Each Monday, a [workflow](.github/workflows/update.yml) asks Google Play about all apps in the list and those in the charts of 20 countries. It adds new apps and publishes a release. For changed certificates, it opens a pull request.

The same by hand:

```sh
cargo build --release
mkdir --parents work
target/release/signers discover --charts --known --out work/packages
target/release/signers fetch work/packages --out work/answers
target/release/signers merge work/answers --changes work/changes.tsv
target/release/signers build --out work/table
```

New apps that never get into a chart are found only in the sitemap, which has the whole catalog of about 4.5 million apps. `discover --sitemap all` reads it. That is about 20 GB, and `fetch` then needs about 12 GB more. With seven proxies and `--requests-per-second 40 --workers 80`, both together took about 20 minutes. `fetch` can be interrupted: the same command continues.

Don't start `--sitemap all` shortly before 04:00 UTC. At about that time, Google builds a new sitemap and removes the files of the old one.

If too many certificates are unreadable or have changed, `merge` stops without saving, because then the answers are probably wrong.

### Proxies

`--proxy` or the variable `SIGNERS_PROXY` has the proxies for all requests, with commas between them: `http://`, `https://`, `socks5://`, or `socks5h://`, which also resolves names there. A comma in a password is written as `%2C`.

The requests are spread over them, and each proxy has its own limit, `--requests-per-second`. One that fails rests for a minute, and another one gets the request. No request goes out directly, even if all of them fail. Without proxies here, `HTTPS_PROXY` and `ALL_PROXY` count.

```sh
SIGNERS_PROXY='http://user:password@proxy.example:8001,http://user:password@proxy.example:8002' \
  target/release/signers fetch work/packages --out work/answers
```

The workflow takes them from the secret `SIGNERS_PROXY`. If it is missing, the workflow asks directly.

## License

[Apache-2.0](LICENSE)
