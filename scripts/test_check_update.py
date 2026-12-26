import pathlib
import tempfile
import unittest

from check_update import build_table, changes, check, name_hash, read_list

ONE, TWO = "01" * 32, "02" * 32
NOW = 1_800_000_000


class ReadList(unittest.TestCase):
    def read(self, name, text):
        with tempfile.TemporaryDirectory() as directory:
            pathlib.Path(directory, name).write_text(text, newline="")
            return read_list(directory)

    def test_reads_what_belongs_there(self):
        name = f"{name_hash('com.example.app')[0]:02x}.tsv"
        apps = self.read(name, f"com.example.app\t{ONE},{TWO}\n")
        self.assertEqual(apps, {"com.example.app": [ONE, TWO]})

    def test_refuses_everything_else(self):
        name = f"{name_hash('com.example.app')[0]:02x}.tsv"
        good = f"com.example.app\t{ONE}\n"
        for file, text in [
            ("notes.txt", good),
            ("zz.tsv", good),
            ("00.tsv", good),
            (name, ""),
            (name, good[:-1]),
            (name, good + good),
            (name, good + "\n"),
            (name, good.replace("\n", "\r\n")),
            (name, f"com.example.app\t{TWO},{ONE}\n"),
            (name, f"com.example.app\t{ONE},{ONE}\n"),
            (name, "com.example.app\tabcd\n"),
            (name, f"`x` | y\t{ONE}\n"),
        ]:
            with self.subTest(file=file, text=text), self.assertRaises(ValueError):
                self.read(file, text)

    def test_refuses_links(self):
        with tempfile.TemporaryDirectory() as directory:
            pathlib.Path(directory, "00.tsv").symlink_to("/etc/hostname")
            with self.assertRaises(ValueError):
                read_list(directory)


class Check(unittest.TestCase):
    old = {"com.example.one": [ONE]}
    new = {"com.example.one": [ONE], "com.example.two": [ONE, TWO]}

    def test_new_apps_are_fine(self):
        check(self.old, self.new, build_table(self.new, NOW), NOW)

    def test_known_apps_stay_as_they_are(self):
        for new in [{"com.example.one": [TWO]}, {"com.example.one": [ONE, TWO]}, {"com.example.two": [ONE]}]:
            with self.subTest(new=new), self.assertRaises(ValueError):
                check(self.old, new, build_table(new, NOW), NOW)

    def test_the_table_has_exactly_the_list(self):
        table = build_table(self.new, NOW)
        other = build_table({**self.new, "com.example.two": [TWO]}, NOW)
        for table in [b"", table[:-1], table + b"\0", other, build_table(self.old, NOW)]:
            with self.assertRaises(ValueError):
                check(self.old, self.new, table, NOW)

    def test_the_table_is_new(self):
        for created in [0, NOW - 100_000, NOW + 100_000, 2**64 - 1]:
            with self.subTest(created=created), self.assertRaises(ValueError):
                check(self.old, self.new, build_table(self.new, created), NOW)

    def test_changes_name_only_changed_apps(self):
        rows = changes(self.new, {**self.new, "com.example.one": [TWO]})
        self.assertEqual(rows, [f"| `com.example.one` | `{ONE}` | `{TWO}` |"])
        with self.assertRaises(ValueError):
            changes(self.new, self.old)


if __name__ == "__main__":
    unittest.main()
