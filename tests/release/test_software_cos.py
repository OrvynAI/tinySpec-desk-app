import argparse
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch
from email.message import Message

spec = importlib.util.spec_from_file_location('software_cos', Path(__file__).resolve().parents[2] / 'tools/publish_software_cos.py')
cos = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cos)


class Missing(Exception):
    def get_status_code(self):
        return 404


class Store:
    def __init__(self):
        self.objects = {}
        self.writes = []

    def head_object(self, Bucket, Key):
        if Key not in self.objects:
            raise Missing()

    def get_object(self, Bucket, Key):
        self.head_object(Bucket, Key)
        return {'Body': types.SimpleNamespace(get_raw_stream=lambda: io.BytesIO(self.objects[Key]))}

    def put_object(self, **args):
        key = args['Key']
        if args.get('ForbidOverwrite') == 'true' and key in self.objects:
            raise ValueError('Overwrite')
        body = args['Body']
        self.objects[key] = body if isinstance(body, bytes) else body.read()
        self.writes.append(key)


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        args = argparse.Namespace(version='v1.2.3', public_commit='a' * 40,
                                  output=self.root / 'stage')
        for name in ('notes', 'validation'):
            path = self.root / (name + '.json')
            path.write_text(json.dumps({'zh-CN': '公开发行说明', 'en': 'Public release information'}))
            setattr(args, name, path)
        for target, suffix in cos.TARGETS.items():
            path = self.root / f'installer_1.2.3_{target}{suffix}'
            path.write_bytes(target.encode())
            setattr(args, target.replace('-', '_'), path)
        args.changelog = self.root / 'changelog.json'
        changelog = {
            'summary': 'Improve desktop installer distribution',
            'changes': [{'category': 'added', 'title': 'COS installer downloads',
                         'details': 'Publish three installers and checksums before updating the index.',
                         'scope': 'All desktop platforms',
                         'validation': 'Local simulated upload tests; live COS not verified.'}],
            'known_issues': ['Live COS permissions remain unverified.'],
            'upgrade_notes': []}
        localized = lambda value: {'zh-CN': '中文说明：' + value, 'en': value}
        changelog['summary'] = localized(changelog['summary'])
        for change in changelog['changes']:
            for field in ('title', 'details', 'scope', 'validation'):
                change[field] = localized(change[field])
        changelog['known_issues'] = [localized(value) for value in changelog['known_issues']]
        args.changelog.write_text(json.dumps(changelog, ensure_ascii=False), encoding='utf-8')
        cos.prepare(args)
        self.stage = args.output
        self.release = json.loads((self.stage / 'release.json').read_bytes())
        config = self.root / 'config.json'
        config.write_text(json.dumps(dict(bucket=cos.BUCKET, region=cos.REGION, secret_id='test', secret_key='test')))
        self.args = argparse.Namespace(stage=self.stage, config=config)
        self.store = Store()
        sdk = types.ModuleType('qcloud_cos')
        sdk.CosConfig = lambda **kwargs: None
        sdk.CosS3Client = lambda config: self.store
        errors = types.ModuleType('qcloud_cos.cos_exception')
        errors.CosServiceError = Missing
        self.modules = patch.dict(sys.modules, {'qcloud_cos': sdk, 'qcloud_cos.cos_exception': errors})
        self.modules.start()
        self.addCleanup(self.modules.stop)
        self.network = patch.object(cos, 'urlopen', self.open_public)
        self.network.start()
        self.addCleanup(self.network.stop)

    def open_public(self, request, timeout):
        from urllib.parse import unquote
        key = unquote(request.full_url.removeprefix(cos.BASE))
        stream = io.BytesIO(self.store.objects[key])
        stream.headers = Message()
        stream.headers['Content-Type'] = 'application/json; charset=utf-8'
        stream.headers['Cache-Control'] = cos.CACHE
        return stream

    def test_publish_index_last_and_retry_without_binary_overwrite(self):
        cos.publish(self.args)
        self.assertEqual(self.store.writes[-1], cos.INDEX)
        self.assertEqual(len(self.store.writes), 5)
        index = json.loads(self.store.objects[cos.INDEX])
        self.assertEqual(index['latest'], 'v1.2.3')
        self.assertEqual(index['releases'], [self.release])
        cos.publish(self.args)
        self.assertEqual(self.store.writes.count(cos.INDEX), 2)
        self.assertEqual(len(self.store.writes), 6)

    def test_detailed_changelog_survives_publication(self):
        cos.publish(self.args)
        entry = json.loads(self.store.objects[cos.INDEX])['releases'][0]
        self.assertEqual(entry['changelog'], self.release['changelog'])

    def test_missing_or_incomplete_changelog_rejected_before_upload(self):
        import copy
        for invalid in (None, {}, {'summary': 'Update', 'changes': []},
                        {'summary': 'Update', 'changes': [{'category': 'added', 'title': 'Feature'}]}):
            with self.subTest(changelog=invalid):
                release = copy.deepcopy(self.release)
                release['changelog'] = invalid
                (self.stage / 'release.json').write_bytes(cos.encode(release))
                with self.assertRaises(ValueError):
                    cos.publish(self.args)
                self.assertEqual(self.store.writes, [])

    def test_both_languages_required_for_all_user_facing_fields(self):
        import copy
        for locale in ('zh-CN', 'en'):
            for field in ('summary', 'title', 'details', 'scope', 'validation',
                          'known_issues', 'upgrade_notes', 'notes', 'release_validation'):
                with self.subTest(locale=locale, field=field):
                    release = copy.deepcopy(self.release)
                    log = release['changelog']
                    if field in ('notes', 'release_validation'):
                        value = release['notes' if field == 'notes' else 'validation']
                    elif field == 'summary':
                        value = log[field]
                    elif field in ('known_issues', 'upgrade_notes'):
                        log[field] = [{'zh-CN': '说明', 'en': 'Description'}]
                        value = log[field][0]
                    else:
                        value = log['changes'][0][field]
                    del value[locale]
                    with self.assertRaises(ValueError):
                        cos.validate_release(release)
        with self.assertRaises(ValueError):
            cos.validate_localized_text({'zh-CN': '说明', 'en': ' '})

    def test_changed_local_file_rejected_before_upload(self):
        (self.stage / self.release['artifacts']['macos-arm64']['filename']).write_bytes(b'changed')
        with self.assertRaises(ValueError):
            cos.publish(self.args)
        self.assertEqual(self.store.writes, [])

    def test_wrong_existing_binary_preserves_index(self):
        item = self.release['artifacts']['macos-arm64']
        self.store.objects[item['key']] = b'wrong'
        with self.assertRaises(ValueError):
            cos.publish(self.args)
        self.assertNotIn(cos.INDEX, self.store.objects)
        self.assertEqual(self.store.objects[item['key']], b'wrong')

    def test_published_version_cannot_change(self):
        cos.publish(self.args)
        original = self.store.objects[cos.INDEX]
        self.release['notes'] = 'Different'
        (self.stage / 'release.json').write_bytes(cos.encode(self.release))
        with self.assertRaises(ValueError):
            cos.publish(self.args)
        self.assertEqual(self.store.objects[cos.INDEX], original)

    def test_unknown_schema_rejected(self):
        self.store.objects[cos.INDEX] = cos.encode({'schema': 'unknown', 'product': cos.PRODUCT, 'channel': 'stable'})
        with self.assertRaises(ValueError):
            cos.publish(self.args)
        self.assertEqual(self.store.writes, [])

    def test_latest_downgrade_rejected(self):
        self.store.objects[cos.INDEX] = cos.encode({
            'schema': cos.SCHEMA, 'product': cos.PRODUCT, 'channel': 'stable',
            'latest': 'v2.0.0', 'releases': []})
        with self.assertRaises(ValueError):
            cos.publish(self.args)
        self.assertEqual(self.store.writes, [])

    def test_anonymous_failure_does_not_publish_index(self):
        with patch.object(cos, 'urlopen', side_effect=OSError('unavailable')):
            with self.assertRaises(OSError):
                cos.publish(self.args)
        self.assertNotIn(cos.INDEX, self.store.objects)

    def test_manifest_requires_all_targets_and_safe_paths(self):
        self.release['artifacts']['macos-arm64']['filename'] = '../bad.dmg'
        with self.assertRaises(ValueError):
            cos.validate_release(self.release)
        del self.release['artifacts']['macos-arm64']
        with self.assertRaises(ValueError):
            cos.validate_release(self.release)


if __name__ == '__main__':
    unittest.main()
