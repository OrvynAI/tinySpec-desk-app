"""Stage and publish frozen desktop installers using the official COS Python SDK."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys
from urllib.parse import quote
from urllib.request import Request, urlopen

SCHEMA = 'tinyspec.software-index.v1'
PRODUCT = 'XANJEE TinySpec Studio'
BUCKET = 'tinspec-1391837347'
REGION = 'ap-guangzhou'
BASE = f'https://{BUCKET}.cos.{REGION}.myqcloud.com/'
INDEX = 'software/latest.json'
CACHE = 'no-cache, max-age=0, must-revalidate'
TARGETS = {'macos-arm64': '.dmg', 'macos-x64': '.dmg', 'windows-x64': '.exe'}


def encode(value):
    return (json.dumps(value, ensure_ascii=False, indent=2) + '\n').encode()


def digest(path):
    result = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            result.update(chunk)
    return result.hexdigest()


def metadata(path, key):
    return {'filename': path.name, 'key': key, 'url': BASE + quote(key),
            'size': path.stat().st_size, 'sha256': digest(path)}


def validate_localized_text(value):
    if not isinstance(value, dict) or any(
            not isinstance(value.get(locale), str) or not value[locale].strip()
            for locale in ('zh-CN', 'en')):
        raise ValueError('Non-empty zh-CN and en translations are required')


def validate_changelog(changelog):
    if not isinstance(changelog, dict):
        raise ValueError('Structured changelog is required')
    validate_localized_text(changelog.get('summary'))
    changes = changelog.get('changes')
    if not isinstance(changes, list) or not changes:
        raise ValueError('At least one detailed change is required')
    for change in changes:
        if not isinstance(change, dict) or change.get('category') not in {
                'added', 'improved', 'fixed', 'changed', 'removed'}:
            raise ValueError('Unknown change category')
        for field in ('title', 'details', 'scope', 'validation'):
            validate_localized_text(change.get(field))
    for field in ('known_issues', 'upgrade_notes'):
        values = changelog.get(field)
        if not isinstance(values, list):
            raise ValueError('Known issues and upgrade notes must be arrays')
        for value in values:
            validate_localized_text(value)


def validate_release(release):
    if not re.fullmatch(r'v\d+\.\d+\.\d+', release['id']):
        raise ValueError('Expected vMAJOR.MINOR.PATCH')
    if not re.fullmatch(r'[0-9a-f]{40}', release['public_commit']):
        raise ValueError('Expected full reviewed public commit')
    validate_localized_text(release.get('notes'))
    validate_localized_text(release.get('validation'))
    validate_changelog(release.get('changelog'))
    if set(release['artifacts']) != set(TARGETS):
        raise ValueError('All three installer targets are required')
    for target, item in list(release['artifacts'].items()) + [('checksums', release['checksums'])]:
        name = item['filename']
        if name in ('.', '..') or Path(name).name != name or '/' in name or '\\' in name:
            raise ValueError('Unsafe filename')
        if target == 'checksums':
            if name != 'SHA256SUMS.txt':
                raise ValueError('Expected SHA256SUMS.txt')
        elif not name.endswith(TARGETS[target]) or release['id'][1:] not in name:
            raise ValueError('Installer filename must include release version and correct extension')
        key = f"software/releases/{release['id']}/{target}/{name}"
        if item['key'] != key or item['url'] != BASE + quote(key):
            raise ValueError('Unexpected object location')
        if item['size'] <= 0 or not re.fullmatch(r'[0-9a-f]{64}', item['sha256']):
            raise ValueError('Invalid size or SHA-256')


def checksum_bytes(release):
    return ''.join(f"{item['sha256']}  {item['filename']}\n"
                   for item in release['artifacts'].values()).encode()


def prepare(args):
    import shutil
    from datetime import datetime, timezone
    changelog = json.loads(args.changelog.read_text(encoding='utf-8'))
    validate_changelog(changelog)
    release = {'id': args.version, 'public_commit': args.public_commit,
               'published_at': datetime.now(timezone.utc).isoformat(),
               'notes': json.loads(args.notes.read_text(encoding='utf-8')),
               'validation': json.loads(args.validation.read_text(encoding='utf-8')), 'changelog': changelog,
               'artifacts': {}}
    paths = {target: getattr(args, target.replace('-', '_')) for target in TARGETS}
    if len({path.name for path in paths.values()}) != 3:
        raise ValueError('Installer filenames must be distinct')
    for target, path in paths.items():
        release['artifacts'][target] = metadata(path, f'software/releases/{args.version}/{target}/{path.name}')
    # Use a new staging directory so a retry cannot silently replace frozen inputs.
    args.output.mkdir(parents=True, exist_ok=False)
    for target, path in paths.items():
        shutil.copyfile(path, args.output / path.name)
    sums = args.output / 'SHA256SUMS.txt'
    sums.write_bytes(checksum_bytes(release))
    release['checksums'] = metadata(sums, f'software/releases/{args.version}/checksums/SHA256SUMS.txt')
    validate_release(release)
    (args.output / 'release.json').write_bytes(encode(release))
    print('Prepared:', args.output)


def verify_public(item):
    request = Request(item['url'], headers={'Cache-Control': 'no-cache'})
    size = 0
    sha = hashlib.sha256()
    with urlopen(request, timeout=120) as response:
        for chunk in iter(lambda: response.read(1024 * 1024), b''):
            size += len(chunk)
            sha.update(chunk)
    if size != item['size'] or sha.hexdigest() != item['sha256']:
        raise ValueError('Anonymous download mismatch')


def publish(args):
    from qcloud_cos import CosConfig, CosS3Client
    from qcloud_cos.cos_exception import CosServiceError
    release = json.loads((args.stage / 'release.json').read_bytes())
    validate_release(release)
    items = list(release['artifacts'].values()) + [release['checksums']]
    for item in items:
        path = args.stage / item['filename']
        if path.stat().st_size != item['size'] or digest(path) != item['sha256']:
            raise ValueError('Frozen local artifact mismatch')
    if (args.stage / 'SHA256SUMS.txt').read_bytes() != checksum_bytes(release):
        raise ValueError('Checksum list mismatch')
    credentials = json.loads(args.config.read_bytes())
    if credentials['bucket'] != BUCKET or credentials['region'] != REGION:
        raise ValueError('Unexpected COS destination')
    client = CosS3Client(CosConfig(Region=REGION, SecretId=credentials['secret_id'],
                                SecretKey=credentials['secret_key'], Scheme='https', Timeout=120))

    def read_index():
        try:
            return client.get_object(Bucket=BUCKET, Key=INDEX)['Body'].get_raw_stream().read()
        except CosServiceError as error:
            if error.get_status_code() != 404:
                raise
            return None

    original = read_index()
    index = json.loads(original) if original is not None else {
        'schema': SCHEMA, 'product': PRODUCT, 'channel': 'stable', 'latest': None, 'releases': []}
    if (index['schema'], index['product'], index['channel']) != (SCHEMA, PRODUCT, 'stable'):
        raise ValueError('Unknown index contract')
    existing = next((entry for entry in index['releases'] if entry['id'] == release['id']), None)
    if existing is not None and existing != release:
        raise ValueError('Published version differs; preserve it and use a new version')
    # Never move latest backwards, including when retrying an older release.
    version = lambda tag: tuple(map(int, tag[1:].split('.')))
    if index['latest'] and version(index['latest']) > version(release['id']):
        raise ValueError('Refusing to downgrade latest')
    for item in items:
        try:
            client.head_object(Bucket=BUCKET, Key=item['key'])
        except CosServiceError as error:
            if error.get_status_code() != 404:
                raise
            with (args.stage / item['filename']).open('rb') as body:
                client.put_object(Bucket=BUCKET, Key=item['key'], Body=body,
                                  ContentType='text/plain; charset=utf-8' if item is release['checksums'] else 'application/octet-stream',
                                  CacheControl='public, max-age=31536000, immutable',
                                  ForbidOverwrite='true')
        # Existing objects are reusable only if their anonymous contents match.
        verify_public(item)
        print('Verified:', item['url'])
    if existing is None:
        index['releases'].append(release)
    index['latest'] = release['id']
    payload = encode(index)
    if read_index() != original:
        raise ValueError('Index changed during upload; retry with the same stage')
    client.put_object(Bucket=BUCKET, Key=INDEX, Body=payload,
                      ContentType='application/json; charset=utf-8', CacheControl=CACHE,
                      **({'ForbidOverwrite': 'true'} if original is None else {}))
    with urlopen(Request(BASE + INDEX, headers={'Cache-Control': 'no-cache'}), timeout=30) as response:
        if response.read() != payload:
            raise ValueError('Anonymous index mismatch')
        if response.headers.get('Cache-Control') != CACHE:
            raise ValueError('Index Cache-Control mismatch')
        if response.headers.get_content_type() != 'application/json':
            raise ValueError('Index Content-Type mismatch')
    print('Published and verified:', BASE + INDEX)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    stage = commands.add_parser('prepare')
    stage.add_argument('--version', required=True)
    stage.add_argument('--public-commit', required=True)
    for name in ('notes', 'validation', 'changelog', 'output', *TARGETS):
        stage.add_argument('--' + name, required=True, type=Path)
    upload = commands.add_parser('publish')
    upload.add_argument('--stage', required=True, type=Path)
    upload.add_argument('--config', required=True, type=Path)
    upload.add_argument('--repositories-verified', required=True, action='store_true',
                        help='Attest both GitHub and Gitee Releases and identical attachments were verified')
    args = parser.parse_args()
    (prepare if args.command == 'prepare' else publish)(args)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        # SDK exceptions may include signed request information; never log their text.
        print('Operation failed:', type(error).__name__, file=sys.stderr)
        sys.exit(1)
