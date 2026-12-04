import unittest

from update_manifest import merge_packages


def entry(version, *, owner="owner", repo="repo", commit="a" * 40, built_at=None):
    return {
        "id": "darner",
        "owner": owner,
        "repo": repo,
        "version": version,
        "source_commit": commit,
        "built_at": built_at or f"2026-12-04T00:00:{version[-2:]}Z",
    }


class MergePackagesTest(unittest.TestCase):
    def test_rebuild_with_same_commit_keeps_each_version(self):
        previous = [entry("2026.12.4.37")]
        additions = [entry("2026.12.4.41")]
        merged = merge_packages(previous, additions)
        self.assertEqual(
            {item["version"] for item in merged},
            {"2026.12.4.37", "2026.12.4.41"},
        )

    def test_same_package_id_in_different_repositories_is_separate(self):
        previous = [
            entry("2026.12.4.41", owner="TrustNo1-Coder", repo="Darner"),
        ]
        additions = [entry("2026.12.4.41", owner="TrustNo1", repo="Darner")]
        merged = merge_packages(previous, additions)
        self.assertEqual(len(merged), 2)

    def test_exact_duplicate_keeps_newest_build(self):
        older = entry("2026.12.4.41", built_at="2026-12-04T01:00:00Z")
        newer = entry("2026.12.4.41", built_at="2026-12-04T02:00:00Z")
        merged = merge_packages([older], [newer])
        self.assertEqual(len(merged), 1)
        self.assertEqual(merged[0]["built_at"], "2026-12-04T02:00:00Z")

    def test_missing_version_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "missing a version"):
            merge_packages([{"id": "darner"}], [])


if __name__ == "__main__":
    unittest.main()
