import os
import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

from reference_personal_switch_smoke import (
    require_fixture_file,
    set_fixture_label,
    snapshot,
)


class PersonalProfileFixtureTests(unittest.TestCase):
    def test_fixture_file_rejects_foreign_database_and_hard_link(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            profile = root / "personal-v2"
            profile.mkdir()
            foreign = root / "reports.sqlite3"
            foreign.write_bytes(b"foreign")
            with self.assertRaises(AssertionError):
                require_fixture_file(foreign, profile)
            linked = profile / "reports.sqlite3"
            os.link(foreign, linked)
            with self.assertRaises(AssertionError):
                require_fixture_file(linked, profile)
            self.assertEqual(foreign.read_bytes(), b"foreign")

    def test_synthetic_setting_edit_requires_matching_schema_and_preserves_other_orgs(
        self,
    ):
        with tempfile.TemporaryDirectory() as temp:
            profile = Path(temp)
            database = profile / "reports.sqlite3"
            with closing(sqlite3.connect(database)) as db:
                db.executescript("""
                    PRAGMA user_version=4;
                    CREATE TABLE kv(name TEXT PRIMARY KEY, json TEXT NOT NULL);
                    CREATE TABLE storage_revision(singleton INTEGER PRIMARY KEY, revision INTEGER);
                    INSERT INTO storage_revision VALUES(1, 7);
                    CREATE TRIGGER kv_add AFTER INSERT ON kv BEGIN
                        UPDATE storage_revision SET revision=revision+1;
                    END;
                """)
            orgs = ["А", "Б", "В", "Г"]
            before = database.read_bytes()
            with self.assertRaises(AssertionError):
                set_fixture_label(profile, orgs, 5, "Недопустимо")
            self.assertEqual(database.read_bytes(), before)
            settings = set_fixture_label(profile, orgs, 4, "Личная копия")
            self.assertEqual(settings["orgNames"], ["А", "Личная копия", "В", "Г"])
            self.assertEqual(snapshot(database, profile), (4, 8, settings))
