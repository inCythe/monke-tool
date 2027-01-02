"""Compile the login provider using a verified controller APK's public signer pin."""
from pathlib import Path
import argparse,os,re,subprocess,tempfile,shutil
HERE=Path(__file__).resolve().parent
def run(*a):return subprocess.run([str(x) for x in a],check=True)
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--monke-apk',required=True,type=Path);a=p.parse_args()
sdk=Path(os.environ.get('ANDROID_HOME',str(Path.home()/'Android/Sdk')));bt=sdk/'build-tools/35.0.0';android=sdk/'platforms/android-34/android.jar'
text=subprocess.check_output(['java','-jar',str(bt/'lib/apksigner.jar'),'verify','--print-certs',str(a.monke_apk)],text=True)
pins=re.findall(r'^Signer #\d+ certificate SHA-256 digest: ([a-fA-F0-9]{64})$',text,re.M);assert len(pins)==1
with tempfile.TemporaryDirectory(prefix='monke-login-') as d:
    d=Path(d);classes=d/'classes';classes.mkdir()
    pin=d/'LoginPin.java';pin.write_text('package astral.login; final class LoginPin { static final String MONKE_SHA256="'+pins[0].lower()+'"; }',encoding='utf-8')
    run('javac','--release','11','-classpath',android,'-d',classes,HERE/'CookieControl.java',pin)
    run('java','-cp',bt/'lib/d8.jar','com.android.tools.r8.D8','--release','--min-api','26','--lib',android,'--output',d,*classes.rglob('*.class'))
    out=HERE.parent/'android/app/src/main/assets/cloner/login.dex';out.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(d/'classes.dex',out)
print('Built login provider; controller signer pin verified.')
