# AGENTS.md

Programs use the table from this repository to decide whether an APK is genuine. A wrong certificate in it makes them refuse a real app or accept a fake one, so correct data comes before more data.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo run --locked -- check
python3 scripts/test_check_update.py
cargo deny --all-features --locked check
```

They mirror `.github/workflows/ci.yml`. After a change to a workflow, also run `zizmor .github`.

## Rules

- `signers/` is written only by `signers merge`. Don't edit it by hand, and don't invent or guess certificates.
- "No answer", "not on Google Play", and "unreadable" are three different things. Don't turn one into another: the first is asked again, the second says nothing about a known app, and the third means that Google has changed its format.
- Don't raise the limits in `src/merge.rs` to get an update through. Find out first why so many certificates are different.
- `docs/format.md` is a public interface. Released programs read the table, so an incompatible change needs a new version and a new file name.
- The signing key is only in the environment `release` on GitHub. The job that runs the code of dependencies must not get it, nor a token that can write. The job that has them checks everything it gets with `scripts/check_update.py`, which uses only the standard library.
- If Google Play limits the requests, ask more slowly or later. Don't solve CAPTCHAs or imitate a browser.
- The address of a proxy can have a password, so it never appears in output, errors, or logs.
- Tests don't use the network. Names of apps in them are `com.example.*`.

## Commits

Imperative subjects in English, up to 72 characters, without a prefix. A body only if the reason isn't obvious. No AI attribution. Branches are `<type>/<topic>`, and pull requests are merged with rebase.
