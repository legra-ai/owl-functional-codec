"""Check that a successful documentation build can publish GitHub Pages."""

from pathlib import Path
import re
import unittest


class GraphArchPagesTests(unittest.TestCase):
    def setUp(self):
        root = Path(__file__).resolve().parents[1]
        self.workflow = (root / ".github/workflows/grapharch.yml").read_text()

    def job(self, name):
        match = re.search(
            rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:\n|\Z)",
            self.workflow, re.MULTILINE | re.DOTALL,
        )
        self.assertIsNotNone(match, f"Missing {name} job")
        return match.group(1)

    def test_build_uploads_a_pages_artifact_from_the_verified_site(self):
        build = self.job("documentation")
        self.assertRegex(build, r"actions/upload-pages-artifact@[0-9a-f]{40}")
        self.assertIn('test -f "$RUNNER_TEMP/grapharch-output/site/index.html"', build)
        self.assertIn("path: ${{ runner.temp }}/grapharch-output/site", build)
        self.assertIn("python3 scripts/test_grapharch_pages.py", build)

    def test_deployment_consumes_the_build_and_publishes_its_url(self):
        deploy = self.job("deploy")
        self.assertIn("needs: documentation", deploy)
        self.assertRegex(deploy, r"actions/deploy-pages@[0-9a-f]{40}")
        self.assertIn("id: deployment", deploy)
        self.assertIn("name: github-pages", deploy)
        self.assertIn("url: ${{ steps.deployment.outputs.page_url }}", deploy)

    def test_only_main_can_receive_deployment_permissions(self):
        deploy = self.job("deploy")
        self.assertIn(
            "if: github.ref == 'refs/heads/main' && github.event_name != 'pull_request'",
            deploy,
        )
        self.assertIn("pages: write", deploy)
        self.assertIn("id-token: write", deploy)
        self.assertNotIn("contents: write", deploy)
        before_jobs, _ = self.workflow.split("\njobs:\n", 1)
        self.assertNotIn("pages: write", before_jobs)
        self.assertNotIn("id-token: write", before_jobs)
        self.assertNotIn("pages: write", self.job("documentation"))

    def test_main_deployments_are_serialized_without_cancelling_publication(self):
        before_jobs, _ = self.workflow.split("\njobs:\n", 1)
        self.assertIn("concurrency:", before_jobs)
        self.assertIn("${{ github.ref }}", before_jobs)
        self.assertIn("cancel-in-progress: false", before_jobs)


if __name__ == "__main__":
    unittest.main()
