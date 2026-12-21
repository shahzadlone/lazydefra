"""Collect license texts for the native Cargo dependency graph and Rust library."""
import json
from pathlib import Path
import shutil
import subprocess
import sys


def collect(target, out):
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--locked', '--format-version', '1', '--filter-platform', target,
    ]))
    # Include build dependencies too. Group only byte-identical texts; similar
    # licenses often carry different copyright holders or additional terms.
    texts = {}
    for package in sorted(metadata['packages'], key=lambda p: (p['name'], p['version'])):
        if package['id'] == metadata['resolve']['root']:
            continue
        label = f"{package['name']} {package['version']} ({package['license']})"
        root = Path(package['manifest_path']).parent
        found = False
        for path in sorted(root.rglob('*')):
            name = path.name.lower()
            if not name.startswith(('license', 'notice', 'copyright', 'copying', 'unlicense')):
                continue
            if path.is_symlink() or not path.is_file():
                continue
            text = path.read_bytes()
            if not text.strip():
                sys.exit(f'{label}: empty notice: {path.name}')
            found |= name.startswith(('license', 'copying', 'unlicense'))
            texts.setdefault(text, []).append(f'{label} / {path.relative_to(root).as_posix()}')
        if not found:
            sys.exit(f'{label}: review missing license text before packaging')

    with (out / 'THIRD-PARTY-NOTICES.txt').open('wb') as file:
        file.write(f'LazyDefra Cargo dependencies for {target}, including build tools.\n'.encode())
        for text, sources in texts.items():
            file.write(b'\n' + b'=' * 72 + b'\n')
            file.write('\n'.join(sources).encode() + b'\n\n')
            file.write(text)
            file.write(b'\n')
    sysroot = Path(subprocess.check_output(['rustc', '--print', 'sysroot'], text=True).strip())
    docs = sysroot / 'share/doc'
    name = 'COPYRIGHT-library.html'
    for product in ('rust', 'rustc'):  # rustup and source installs (including Homebrew)
        notice = docs / product / name
        if notice.is_file():
            shutil.copyfile(notice, out / name)
            return
    sys.exit(f'Missing {name} under {docs}/rust or {docs}/rustc')


if __name__ == '__main__':
    collect(sys.argv[1], Path(sys.argv[2]))
