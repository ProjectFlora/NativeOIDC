import unittest

from ci_runner_retry import decide

# Job and annotation shapes from real CI runs: 47413549478 (runner not
# acquired on main) and 48410103370 (superseded by a newer push).
NOT_ACQUIRED = [
    "The job was not acquired by Runner of type hosted even after multiple attempts",
    "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.",
]
SUPERSEDED = ["Canceling since a higher priority waiting request for rust-ci-refs/heads/main exists"]


def run(**overrides):
    base = {"id": 100, "event": "push", "conclusion": "failure", "run_attempt": 1}
    base.update(overrides)
    return base


def job(job_id, name, conclusion, runner="GitHub Actions 1"):
    return {"id": job_id, "name": name, "conclusion": conclusion, "status": "completed", "runner_name": runner}


def stuck_apple_run():
    jobs = [
        job(1, "Select CI jobs", "success"),
        job(2, "Rust, Python, docs, and bindings", "success"),
        job(3, "Apple package and adapters validation (Xcode 26, iOS 18)", "cancelled", runner=""),
        job(4, "Apple package and adapters validation (Xcode 27, iOS latest)", "success"),
        job(5, "MSRV", "skipped", runner=None),
        job(6, "Apple validation", "failure"),
        job(7, "CI result", "failure"),
        job(8, "PR report", "success"),
    ]
    return jobs, {3: NOT_ACQUIRED}


class DecideTests(unittest.TestCase):
    def test_retries_when_only_a_runner_was_not_acquired(self):
        jobs, annotations = stuck_apple_run()
        retry, reason = decide(run(), jobs, annotations, newest_run_id=100)
        self.assertTrue(retry)
        self.assertIn("Xcode 26, iOS 18", reason)

    def test_retries_pull_request_runs(self):
        jobs, annotations = stuck_apple_run()
        self.assertTrue(decide(run(event="pull_request"), jobs, annotations, 100)[0])

    def test_retries_when_several_legs_were_not_acquired(self):
        jobs, annotations = stuck_apple_run()
        jobs[3] = job(4, "Apple package and adapters validation (Xcode 27, iOS latest)", "cancelled", runner=None)
        annotations[4] = NOT_ACQUIRED
        retry, reason = decide(run(), jobs, annotations, 100)
        self.assertTrue(retry)
        self.assertIn("Xcode 27", reason)

    def test_keeps_a_real_failure_visible(self):
        jobs, annotations = stuck_apple_run()
        jobs[1] = job(2, "Rust, Python, docs, and bindings", "failure")
        retry, reason = decide(run(), jobs, annotations, 100)
        self.assertFalse(retry)
        self.assertIn("Rust, Python, docs, and bindings (failure)", reason)

    def test_skips_a_superseded_run(self):
        jobs, annotations = stuck_apple_run()
        retry, reason = decide(run(), jobs, annotations, newest_run_id=101)
        self.assertFalse(retry)
        self.assertIn("superseded by run 101", reason)

    def test_skips_a_concurrency_cancellation(self):
        jobs, _ = stuck_apple_run()
        self.assertFalse(decide(run(), jobs, {3: SUPERSEDED}, 100)[0])

    def test_skips_a_cancellation_without_annotation(self):
        jobs, _ = stuck_apple_run()
        self.assertFalse(decide(run(), jobs, {}, 100)[0])

    def test_skips_a_job_cancelled_after_its_runner_started(self):
        jobs, annotations = stuck_apple_run()
        jobs[2] = job(3, "Apple package and adapters validation (Xcode 26, iOS 18)", "cancelled", runner="GitHub Actions 9")
        self.assertFalse(decide(run(), jobs, annotations, 100)[0])

    def test_retries_only_the_first_attempt(self):
        jobs, annotations = stuck_apple_run()
        retry, reason = decide(run(run_attempt=2), jobs, annotations, 100)
        self.assertFalse(retry)
        self.assertIn("only one automatic retry", reason)

    def test_skips_runs_that_did_not_fail(self):
        jobs, annotations = stuck_apple_run()
        for conclusion in ("cancelled", "success", None):
            with self.subTest(conclusion=conclusion):
                self.assertFalse(decide(run(conclusion=conclusion), jobs, annotations, 100)[0])

    def test_skips_other_events(self):
        jobs, annotations = stuck_apple_run()
        for event in ("workflow_dispatch", "schedule", "pull_request_target"):
            with self.subTest(event=event):
                self.assertFalse(decide(run(event=event), jobs, annotations, 100)[0])


if __name__ == "__main__":
    unittest.main()
