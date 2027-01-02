"""Build Monke's own optional adapter assets; requires the controller APK signer.

python native-headless/build_assets.py --monke-apk <Monke.apk>
Requires cargo/aarch64-linux-android, a JDK and Android SDK/NDK 27.2.12479018.
Does not read, modify, fetch or distribute a Roblox APK.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
OUT = HERE.parent / 'android/app/src/main/assets/cloner'


def run(*args, **kwargs):
    return subprocess.run([str(a) for a in args], check=True, **kwargs)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--monke-apk', required=True, type=Path)
    a = p.parse_args()
    sdk = Path(os.environ.get('ANDROID_HOME', str(Path.home() / 'Android/Sdk')))
    bt = sorted((sdk / 'build-tools').iterdir(), key=lambda p: [int(n) for n in p.name.split('.') if n.isdigit()])[-1]
    jar = sdk / 'platforms/android-34/android.jar'
    ndk = sdk / 'ndk/27.2.12479018/toolchains/llvm/prebuilt'
    host = next(p for p in ndk.iterdir() if p.is_dir())
    windows = os.name == 'nt'
    compiler = host / ('bin/clang.exe' if windows else 'bin/clang')
    signer = bt / 'lib/apksigner.jar'
    cert = subprocess.check_output(['java', '-jar', str(signer), 'verify', '--print-certs', str(a.monke_apk)], text=True)
    hashes = re.findall(r'^Signer #\d+ certificate SHA-256 digest: ([0-9a-fA-F]{64})$', cert, re.M)
    if len(hashes) != 1:
        raise ValueError('Expected one verified controller signer')
    env = os.environ.copy()
    env['CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER'] = str(compiler)
    env['CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS'] = '-C link-arg=--target=aarch64-linux-android26'
    run('cargo', 'test', '--manifest-path', HERE / 'native/Cargo.toml', '--offline')
    run('cargo', 'build', '--release', '--target', 'aarch64-linux-android', '--manifest-path', HERE / 'native/Cargo.toml', '--offline', env=env)
    with tempfile.TemporaryDirectory(prefix='monke-adapter-') as d:
        d = Path(d); classes = d / 'classes'; classes.mkdir()
        (d / 'RenderPin.java').write_text('package astral.render; final class RenderPin { static final String MONKE_SHA256 = "' + hashes[0].lower() + '"; }', encoding='utf-8')
        run('javac', '--release', '11', '-encoding', 'utf-8', '-classpath', jar, '-d', classes, HERE / 'RenderControl.java', d / 'RenderPin.java')
        run('java', '-cp', bt / 'lib/d8.jar', 'com.android.tools.r8.D8', '--release', '--min-api', '26', '--lib', jar, '--output', d, *classes.rglob('*.class'))
        OUT.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(d / 'classes.dex', OUT / 'headless.dex')
    shutil.copyfile(HERE / 'native/target/aarch64-linux-android/release/libmonke_visual_jobs.so', OUT / 'libmonke_visual_jobs.so')
    shutil.copyfile(HERE / 'profiles.tsv', OUT / 'profiles.tsv')
    print('Built headless assets pinned to controller signer ' + hashes[0])


if __name__ == '__main__':
    main()
