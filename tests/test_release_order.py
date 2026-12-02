import json
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, call, patch

from scripts.promote_windows_release import (
    ARCHIVE,
    PUBLISHED_RELEASE_ATTEMPTS,
    choose_release,
    newest_release,
    release_by_tag,
)


OLD = "a" * 40
NEW = "b" * 40


def build_tag(commit):
    return f"build-{commit[:12]}"


def uploaded(name):
    return {"name": name, "state": "uploaded", "size": 1}


def release(commit, **overrides):
    return {
        "tag_name": build_tag(commit),
        "draft": False,
        "prerelease": False,
        "assets": [uploaded(ARCHIVE), uploaded(f"{ARCHIVE}.sha256")],
        **overrides,
    }


class ReleaseOrdering(unittest.TestCase):
    def test_an_older_build_published_last_cannot_replace_a_newer_build(self):
        targets = {build_tag(OLD): OLD, build_tag(NEW): NEW}
        fetch = Mock(side_effect={
            build_tag(OLD): release(OLD, published_at="2026-11-26T12:00:00Z"),
            build_tag(NEW): release(NEW, published_at="2026-11-26T11:00:00Z"),
        }.get)
        self.assertEqual(newest_release([NEW, OLD], targets, OLD, fetch), build_tag(NEW))
        fetch.assert_called_once_with(build_tag(NEW))

    def test_latest_can_fall_back_to_the_last_complete_release(self):
        targets = {build_tag(OLD): OLD, build_tag(NEW): NEW}
        incomplete = [
            None,
            release(NEW, draft=True),
            release(NEW, prerelease=True),
            release(NEW, assets=[uploaded(ARCHIVE)]),
            release(NEW, assets=[uploaded(f"{ARCHIVE}.sha256"), {**uploaded(ARCHIVE), "size": 0}]),
            release(NEW, assets=[uploaded(ARCHIVE), {**uploaded(f"{ARCHIVE}.sha256"), "state": "starter"}]),
        ]
        for candidate in incomplete:
            with self.subTest(candidate=candidate):
                fetch = Mock(side_effect=[candidate, release(OLD)])
                self.assertEqual(
                    newest_release([NEW, OLD], targets, OLD, fetch), build_tag(OLD)
                )
                self.assertEqual(fetch.call_args_list, [call(build_tag(NEW)), call(build_tag(OLD))])

    @patch("scripts.promote_windows_release.sleep")
    def test_a_just_published_build_is_retried_until_the_release_and_both_assets_are_visible(self, sleep):
        targets = {build_tag(OLD): OLD, build_tag(NEW): NEW}
        fetch = Mock(side_effect=[
            None,
            release(NEW, draft=True),
            release(NEW, assets=[uploaded(ARCHIVE)]),
            release(NEW),
        ])
        self.assertEqual(newest_release([NEW, OLD], targets, NEW, fetch), build_tag(NEW))
        self.assertEqual(fetch.call_args_list, [call(build_tag(NEW))] * 4)
        self.assertEqual(sleep.call_count, 3)

    @patch("scripts.promote_windows_release.sleep")
    def test_a_missing_just_published_build_fails_instead_of_promoting_an_older_release(self, sleep):
        targets = {build_tag(OLD): OLD, build_tag(NEW): NEW}
        fetch = Mock(side_effect={build_tag(NEW): None, build_tag(OLD): release(OLD)}.get)
        with self.assertRaisesRegex(SystemExit, "not visible with both uploaded assets"):
            newest_release([NEW, OLD], targets, NEW, fetch)
        self.assertEqual(fetch.call_args_list, [call(build_tag(NEW))] * PUBLISHED_RELEASE_ATTEMPTS)
        self.assertEqual(sleep.call_count, PUBLISHED_RELEASE_ATTEMPTS - 1)

    def test_the_just_published_tag_must_target_its_first_parent_main_commit(self):
        fetch = Mock()
        for history, targets in [
            ([NEW], {build_tag(NEW): OLD}),
            ([OLD], {build_tag(NEW): NEW}),
            ([NEW], {}),
        ]:
            with self.subTest(history=history, targets=targets):
                with self.assertRaisesRegex(SystemExit, "does not match its first-parent main commit"):
                    newest_release(history, targets, NEW, fetch)
        fetch.assert_not_called()

    @patch("scripts.promote_windows_release.subprocess.run")
    def test_release_lookup_distinguishes_not_found_from_other_api_errors(self, run):
        ready = release(NEW)
        run.side_effect = [
            subprocess.CompletedProcess([], 1, "HTTP/2.0 404 Not Found\n\n{}", "Not Found"),
            subprocess.CompletedProcess([], 0, f"HTTP/2.0 200 OK\n\n{json.dumps(ready)}", ""),
            subprocess.CompletedProcess([], 1, "HTTP/2.0 403 Forbidden\n\n{}", "Forbidden"),
        ]
        repo, tag = "example/w11term", build_tag(NEW)
        self.assertIsNone(release_by_tag(repo, tag))
        self.assertEqual(release_by_tag(repo, tag), ready)
        with self.assertRaisesRegex(SystemExit, "Forbidden"):
            release_by_tag(repo, tag)
        request = call(
            ["gh", "api", "--include", f"repos/{repo}/releases/tags/{tag}"],
            capture_output=True, encoding="utf-8",
        )
        self.assertEqual(run.call_args_list, [request] * 3)

    def test_reads_main_first_parent_order_and_uses_actual_tag_targets(self):
        with tempfile.TemporaryDirectory() as repo:
            def git(*args):
                return subprocess.check_output(
                    [
                        "git", "-c", "user.name=Release Tests", "-c", "user.email=tests@example.invalid",
                        "-c", "commit.gpgsign=false", "-c", "tag.gpgSign=false", *args,
                    ],
                    cwd=repo,
                    encoding="utf-8",
                ).strip()

            git("init", "-q", "-b", "main", "--template=")
            git("commit", "-q", "--allow-empty", "-m", "Older merge")
            older = git("rev-parse", "HEAD")
            git("tag", build_tag(older), older)
            git("switch", "-q", "-c", "topic")
            git("commit", "-q", "--allow-empty", "-m", "Topic commit")
            topic = git("rev-parse", "HEAD")
            git("tag", build_tag(topic), topic)
            git("switch", "-q", "main")
            git("merge", "-q", "--no-ff", "topic", "-m", "Merge topic")
            tip = git("rev-parse", "HEAD")
            git("tag", "-a", build_tag(tip), "-m", "Published build", tip)
            git("update-ref", "refs/remotes/origin/main", tip)
            # A publisher can be running from an older checked-out commit.
            git("switch", "-q", "--detach", older)

            def output(executable, *args):
                self.assertEqual(executable, "git")
                return subprocess.check_output(["git", *args], cwd=repo, encoding="utf-8")

            with patch("scripts.promote_windows_release.output", side_effect=output):
                releases = {data["tag_name"]: data for data in [release(topic), release(older), release(tip)]}
                fetch = Mock(side_effect=releases.get)
                self.assertEqual(
                    choose_release(older, fetch), build_tag(tip)
                )
                del releases[build_tag(tip)]
                self.assertEqual(choose_release(older, fetch), build_tag(older))
                self.assertNotIn(call(build_tag(topic)), fetch.call_args_list)
