import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest


SCRIPT = Path(__file__).with_name('ci_route.sh').resolve()
CI = SCRIPT.parents[1] / 'workflows/ci.yml'


class CiRouteTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def route(self, event, manual=''):
        env = dict(os.environ, GITHUB_EVENT_NAME=event, MANUAL_PACKAGE=manual,
                   RUNNER_TEMP=str(self.root))
        lines = subprocess.check_output(['bash', SCRIPT], cwd=self.root,
                                        env=env, text=True).splitlines()
        return {name for name, _, value in (line.partition('=') for line in lines) if value == 'true'}

    def git(self, *args):
        subprocess.run(['git', '-c', 'user.name=Test', '-c', 'user.email=test@example.com',
                        '-c', 'commit.gpgsign=false', *args], cwd=self.root, check=True,
                       stdout=subprocess.DEVNULL)

    def test_pr_changes(self):
        self.git('init', '-q')
        asset = self.root / 'src/grab-it/src-tauri/face-models/LICENSE'
        asset.parent.mkdir(parents=True)
        asset.write_text('license')
        self.git('add', '.')
        self.git('commit', '-qm', 'base')
        front = self.root / 'src/grab-it/src/main.ts'
        front.parent.mkdir(parents=True)
        front.write_text('change')
        self.git('add', '.')
        self.git('commit', '-qm', 'ordinary')
        self.assertEqual(self.route('pull_request'), {'code'})
        asset.rename(self.root / 'LICENSE')
        self.git('add', '-A')
        self.git('commit', '-qm', 'move bundle input')
        self.assertEqual(self.route('pull_request'), {'code', 'package'})

    def test_which_jobs_a_change_needs(self):
        self.git('init', '-q')
        self.git('commit', '-qm', 'base', '--allow-empty')
        for paths, jobs in [
            (['README.md', 'docs/releases.md', 'docs/assets/animkit.py'], set()),
            (['src/grab-it-docs/src/content/docs/index.mdx'], {'docs'}),
            (['src/grab-it-docs/public/install.sh'], {'docs', 'installer'}),
            (['src/grab-it/src-tauri/skill/SKILL.md'], {'code', 'package'}),
            (['src/grab-it/src/notes.md'], set()),
            (['src/grab-it/src-tauri/src/lib.rs', 'docs/releases.md'], {'code'}),
            (['.github/workflows/install.yml'], {'code', 'installer', 'package'}),
            (['package-lock.json'], {'code', 'docs', 'package'}),
        ]:
            with self.subTest(paths):
                for path in paths:
                    file = self.root / path
                    file.parent.mkdir(parents=True, exist_ok=True)
                    with file.open('a') as out:
                        out.write('change')
                    self.git('add', path)
                self.git('commit', '-qm', 'change')
                self.assertEqual(self.route('pull_request'), jobs)

    def test_dispatch_and_release(self):
        self.assertEqual(self.route('workflow_dispatch', 'false'), {'code'})
        self.assertEqual(self.route('workflow_dispatch', 'true'), {'code', 'package'})
        self.assertEqual(self.route('push'), {'code', 'package'})


class RequiredChecksTests(unittest.TestCase):
    def setUp(self):
        jobs = re.split(r'^  (\S+):$', CI.read_text().split('\njobs:\n')[1], flags=re.M)
        self.jobs = dict(zip(jobs[1::2], jobs[2::2]))
        self.required = self.jobs.pop('required')

    def test_it_always_reports_and_waits_for_every_job(self):
        needs = re.search(r'^    needs: \[(.*)\]$', self.required, re.M).group(1).split(', ')
        self.assertEqual(sorted(needs), sorted(self.jobs))
        self.assertIn('\n    if: always()\n', self.required)
        self.assertNotIn('paths', CI.read_text().split('workflow_dispatch:')[0])

    @unittest.skipUnless(shutil.which('jq'), 'needs jq')
    def test_it_passes_only_when_every_job_that_had_to_run_passed(self):
        script = textwrap.dedent(self.required.split('run: |\n')[1])
        for results, passes in [
            ({}, True),
            ({'checks': 'skipped', 'build': 'skipped'}, True),
            ({'checks': 'failure'}, False),
            ({'e2e-windows': 'cancelled'}, False),
            ({'route': 'failure', 'checks': 'skipped'}, False),
            ({'route': 'skipped'}, False),
        ]:
            needs = {job: {'result': results.get(job, 'success')} for job in self.jobs}
            with self.subTest(results):
                done = subprocess.run(['bash', '-e', '-c', script], stdout=subprocess.DEVNULL,
                                      env=dict(os.environ, NEEDS=json.dumps(needs)))
                self.assertEqual(done.returncode == 0, passes)
