import unittest

from package_gate import latest_package, needs_build


def entry(version, sha, owner="readmet3xt-lab", repo="foxhound", built_at="2026-12-04T00:00:00Z"):
    return {
        "id": "foxhound",
        "owner": owner,
        "repo": repo,
        "version": version,
        "source_commit": sha,
        "built_at": built_at,
    }


class PackageGateTest(unittest.TestCase):
    def test_same_latest_sha_skips(self):
        packages = [entry("2026.12.4.42", "5e44415")]
        self.assertFalse(needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "5e44415"))

    def test_different_latest_sha_builds(self):
        packages = [entry("2026.12.4.42", "5e44415")]
        self.assertTrue(needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "1111111"))

    def test_no_previous_entry_builds(self):
        self.assertTrue(needs_build([], "foxhound", "readmet3xt-lab", "foxhound", "5e44415"))

    def test_missing_source_sha_skips(self):
        packages = [entry("2026.12.4.42", "5e44415")]
        self.assertFalse(needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", ""))

    def test_force_builds_same_sha(self):
        packages = [entry("2026.12.4.42", "5e44415")]
        self.assertTrue(
            needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "5e44415", force=True)
        )

    def test_uses_newest_entry_not_oldest(self):
        packages = [
            entry("2026.12.4.41", "oldsha", built_at="2026-12-04T01:00:00Z"),
            entry("2026.12.4.42", "newsha", built_at="2026-12-04T02:00:00Z"),
        ]
        self.assertFalse(
            needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "newsha")
        )
        self.assertTrue(
            needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "oldsha")
        )

    def test_other_repository_does_not_count(self):
        packages = [entry("2026.12.4.42", "5e44415", owner="TrustNo1-Coder", repo="Darner")]
        self.assertTrue(
            needs_build(packages, "foxhound", "readmet3xt-lab", "foxhound", "5e44415")
        )
        self.assertEqual(
            latest_package(packages, "foxhound", "readmet3xt-lab", "foxhound"), None
        )


if __name__ == "__main__":
    unittest.main()
