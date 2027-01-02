"""Build the ARM64 read-only stats broker and copy it into Monke's assets."""
from pathlib import Path
import os
import shutil
import subprocess

here = Path(__file__).resolve().parent
sdk = Path(os.environ.get("ANDROID_HOME", str(Path.home() / "Android/Sdk")))
ndk = Path(os.environ.get("ANDROID_NDK_HOME", str(sdk / "ndk/27.2.12479018")))
host = "windows-x86_64" if os.name == "nt" else "linux-x86_64"
clang = ndk / f"toolchains/llvm/prebuilt/{host}/bin/clang{'.exe' if os.name == 'nt' else ''}"
env = os.environ.copy()
env["CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"] = str(clang)
env["CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS"] = "-C link-arg=--target=aarch64-linux-android26"
subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "--target", "aarch64-linux-android"], cwd=here, env=env, check=True)
out = here.parent / "android/app/src/main/assets/monke-proc"
out.parent.mkdir(parents=True, exist_ok=True)
shutil.copyfile(here / "target/aarch64-linux-android/release/monke-proc", out)
print("Built and copied ARM64 stats broker.")
