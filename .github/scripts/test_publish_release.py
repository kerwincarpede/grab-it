import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name('publish_release.sh').resolve()

GITHUB = r'''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
state = Path(os.environ['STATE'])
github = json.loads(state.read_text())
words = ' '.join(sys.argv)
tool = Path(sys.argv[0]).name
call = 'upload' if tool == 'curl' else 'delete' if 'DELETE' in words else 'publish' if 'PATCH' in words else 'read'
github['calls'].append(call)
failed = github['fail'].get(call, 0) > 0
if failed:
    github['fail'][call] -= 1
if call == 'upload':
    failed = failed or 'latest.json' in github['assets'].values()
    github['assets']['9'] = 'latest.json'
elif call == 'delete' and not failed:
    del github['assets'][words.rsplit('/', 1)[1]]
elif call == 'publish' and not failed:
    github['draft'] = False
elif '/assets' in words:
    print('\n'.join(id for id, name in github['assets'].items() if name == 'latest.json'))
elif call == 'read':
    print(json.dumps(github['draft']))
state.write_text(json.dumps(github))
sys.exit(22 if failed else 0)
'''


@unittest.skipUnless(shutil.which('bash'), 'needs bash')
class PublishRelease(unittest.TestCase):
    def run_with(self, assets=None, draft=True, fail=None):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name, body in [('gh', GITHUB), ('curl', GITHUB), ('sleep', '#!/bin/sh\n')]:
                (root / name).write_text(body)
                (root / name).chmod(0o755)
            state = root / 'state.json'
            state.write_text(json.dumps({
                'assets': {'1': 'Grab-it.deb', **(assets or {})}, 'draft': draft, 'fail': fail or {}, 'calls': [],
            }))
            env = dict(os.environ, PATH=f"{root}{os.pathsep}{os.environ['PATH']}", STATE=str(state),
                       GITHUB_REPOSITORY='o/r', RELEASE_ID='7', GH_TOKEN='token', NAME='1.2.3-rc-1')
            done = subprocess.run(['bash', str(SCRIPT)], cwd=root, env=env, capture_output=True, text=True)
            return done, json.loads(state.read_text())

    def assert_published(self, done, github):
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertFalse(github['draft'])
        self.assertEqual(sorted(github['assets'].values()), ['Grab-it.deb', 'latest.json'])

    def test_a_first_run(self):
        self.assert_published(*self.run_with())

    def test_a_manifest_left_by_a_failed_run_is_replaced(self):
        done, github = self.run_with(assets={'2': 'latest.json'})
        self.assert_published(done, github)
        self.assertNotIn('2', github['assets'])

    def test_a_refused_call_is_tried_again(self):
        for call in ['upload', 'publish']:
            with self.subTest(call):
                self.assert_published(*self.run_with(fail={call: 2}))
                done, github = self.run_with(fail={call: 3})
                self.assertNotEqual(done.returncode, 0)
                self.assertTrue(github['draft'])

    def test_a_published_release_is_left_alone(self):
        done, github = self.run_with(assets={'2': 'latest.json'}, draft=False)
        self.assertEqual(done.returncode, 0)
        self.assertEqual(set(github['calls']), {'read'})


if __name__ == '__main__':
    unittest.main()
