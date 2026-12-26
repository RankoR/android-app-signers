"""Checks what the job `collect` made before the job `publish` signs and pushes it.

The first job runs the code of all dependencies, so its result is not trusted. This script uses nothing but
the standard library, and builds the table a second time by docs/format.md.

Nothing can show here that a new app has the right certificate. But no app that is in the list already can
get another one without a pull request, and the table can't differ from the list that everybody can read.
"""

import hashlib
import pathlib
import re
import struct
import sys
import time

LINE = re.compile(r"([A-Za-z0-9._]{1,255})\t([0-9a-f]{64}(?:,[0-9a-f]{64})*)")
MAX_AGE = 24 * 60 * 60


def name_hash(package):
    return hashlib.sha256(package.encode()).digest()


def read_list(directory):
    """Returns the certificates of each app. Every file has to be exactly as `signers merge` writes it."""
    apps = {}
    for path in sorted(pathlib.Path(directory).iterdir()):
        if path.is_symlink() or not path.is_file() or not re.fullmatch(r"[0-9a-f]{2}\.tsv", path.name):
            raise ValueError(f"unexpected file {path.name!r}")
        text = path.read_bytes().decode("ascii")
        if not text.endswith("\n"):
            raise ValueError(f"{path.name}: the last line has no end")
        previous = ""
        for line in text[:-1].split("\n"):
            match = LINE.fullmatch(line)
            if not match:
                raise ValueError(f"{path.name}: malformed line {line!r}")
            package, signers = match[1], match[2].split(",")
            if signers != sorted(set(signers)):
                raise ValueError(f"{package}: the certificates repeat or are not sorted")
            if package <= previous or f"{name_hash(package)[0]:02x}.tsv" != path.name:
                raise ValueError(f"{package} is not where it belongs")
            apps[package] = signers
            previous = package
    return apps


def build_table(apps, created):
    records = sorted(
        (name_hash(package)[:16], bytes.fromhex(signer))
        for package, signers in apps.items()
        for signer in signers
    )
    header = struct.pack(">8sIIQ8x", b"APPSIGN\0", 1, len(records), created)
    return header + b"".join(name for name, _ in records) + b"".join(signer for _, signer in records)


def check(old, new, table, now):
    """Requires that no known app has changed or is gone, and that the table has the new list."""
    for package, signers in old.items():
        if new.get(package) != signers:
            raise ValueError(f"{package} has changed or is gone")
    if len(table) < 32:
        raise ValueError("the table has no header")
    (created,) = struct.unpack_from(">Q", table, 16)
    if not now - MAX_AGE <= created <= now + 60:
        raise ValueError("the table is not from today")
    if table != build_table(new, created):
        raise ValueError("the table doesn't match the list")


def changes(new, changed):
    """The apps with other certificates, as rows of a Markdown table."""
    if new.keys() != changed.keys():
        raise ValueError("the list with changed certificates has other apps")
    return [
        f"| `{package}` | `{','.join(new[package])}` | `{','.join(changed[package])}` |"
        for package in sorted(new)
        if new[package] != changed[package]
    ]


def main(current, result):
    result = pathlib.Path(result)
    # The steps after this one write further files there, so nothing may wait for them, such as a link.
    for path in result.iterdir():
        if path.is_symlink() or path.name not in {"list", "table", "changes.tsv", "list-with-changes"}:
            raise ValueError(f"unexpected file {path.name!r}")
    old, new = read_list(current), read_list(result / "list")
    check(old, new, (result / "table").read_bytes(), time.time())
    print(f"{len(new)} apps, {len(new) - len(old)} of them new")

    rows = []
    if (result / "list-with-changes").exists():
        rows = changes(new, read_list(result / "list-with-changes"))
        if not rows:
            raise ValueError("the list with changed certificates has no changes")
    if rows:
        body = [
            f"Google Play shows other certificates for {len(rows)} apps than the list.",
            "Each update with changes replaces this branch. These are the first 200:",
            "",
            "| App | In the list | Now |",
            "| --- | --- | --- |",
            *rows[:200],
        ]
        (result / "changes.md").write_text("\n".join(body) + "\n")
        print(f"{len(rows)} apps with other certificates")


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except ValueError as error:
        sys.exit(f"error: {error}")
