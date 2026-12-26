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

Each Monday, a [workflow](.github/workflows/update.yml) asks Google Play about all apps in the list, those in the charts of 20 countries, and those in a random tenth of the sitemap. It adds new apps and publishes a release. For changed certificates, it opens a pull request.

The same by hand:

```sh
cargo build --release
mkdir --parents work
target/release/signers discover --charts --known --sitemap 9000 --out work/packages
target/release/signers fetch work/packages --out work/answers
target/release/signers merge work/answers --changes work/changes.tsv
target/release/signers build --out work/table
```

`--sitemap all` takes the whole catalog. That is about 20 GB of downloads and 100,000 further requests, so it takes several hours. `fetch` can be interrupted: the same command continues.

If too many certificates are unreadable or have changed, `merge` stops without saving, because then the answers are probably wrong.

### Proxy

`--proxy` or the variable `SIGNERS_PROXY` sends all requests through a proxy: `http://`, `https://`, `socks5://`, or `socks5h://`, which also resolves names there. If the proxy doesn't work, the requests fail and never go out directly. Without either of them, `HTTPS_PROXY` and `ALL_PROXY` count.

```sh
SIGNERS_PROXY='socks5h://user:password@proxy.example:1080' target/release/signers fetch work/packages --out work/answers
```

The workflow takes the proxy from the secret `SIGNERS_PROXY`, if there is one.

## License

[Apache-2.0](LICENSE)
