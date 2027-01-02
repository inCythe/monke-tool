"""Emulate the exact AArch64 bridge assembly; no Android behavior is inferred."""
import re
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from capstone import Cs,CS_ARCH_ARM64,CS_MODE_ARM
from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
from unicorn import arm64_const as reg

HERE=Path(__file__).resolve().parent.parent


def sections(data):
    at=struct.unpack_from('<Q',data,40)[0];size,count,index=struct.unpack_from('<HHH',data,58)
    items=[struct.unpack_from('<IIQQQQIIQQ',data,at+i*size) for i in range(count)]
    s=items[index];strings=data[s[4]:s[4]+s[5]]
    return {strings[s[0]:strings.find(b'\0',s[0])].decode():s for s in items}


class Bridge(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        source=(HERE/'native/src/android.rs').read_text(encoding='utf-8')
        asm=re.search(r'global_asm!\(r#"(.*?)"#\);',source,re.S).group(1)
        clang=Path.home()/'Android/Sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe'
        with tempfile.TemporaryDirectory(prefix='monke-bridge-abi-') as folder:
            p=Path(folder);(p/'bridge.S').write_text(asm,encoding='utf-8')
            subprocess.run([str(clang),'--target=aarch64-linux-android26','-c',str(p/'bridge.S'),'-o',str(p/'bridge.o')],check=True)
            data=(p/'bridge.o').read_bytes()
        table=sections(data);s=table['.text'];text=data[s[4]:s[4]+s[5]]
        sym=table['.symtab'];strings=table['.strtab'];names=data[strings[4]:strings[4]+strings[5]]
        cls.bridges={}
        for at in range(sym[4],sym[4]+sym[5],sym[9]):
            n,info,_,_,value,size=struct.unpack_from('<IBBHQQ',data,at)
            name=names[n:names.find(b'\0',n)].decode()
            if name in ('monke_visual_prepare','monke_visual_draw'):cls.bridges[name]=text[value:value+size]
        assert len(cls.bridges)==2

    def test_forward_and_skip_preserve_abi(self):
        code_at=0x1000000;stack=0x2008000;target=0x3000000;returned=0x4000000
        for name,code in self.bridges.items():
            instructions=list(Cs(CS_ARCH_ARM64,CS_MODE_ARM).disasm(code,code_at))
            calls=[i.address for i in instructions if i.mnemonic=='bl'];self.assertEqual(len(calls),1)
            for skip in (False,True):
                with self.subTest(name=name,skip=skip):
                    uc=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
                    for address in (code_at,0x2000000,target,returned):uc.mem_map(address,0x10000)
                    uc.mem_write(code_at,code);uc.mem_write(stack,b'original stack args'+bytes(30))
                    original=[0x555500000+i*4099 for i in range(9)]
                    floats=[0x123456789abcdef00112233445566770+i for i in range(8)]
                    for i,n in enumerate(original):uc.reg_write(getattr(reg,'UC_ARM64_REG_X'+str(i)),n)
                    for i,n in enumerate(floats):uc.reg_write(getattr(reg,'UC_ARM64_REG_Q'+str(i)),n)
                    uc.reg_write(reg.UC_ARM64_REG_SP,stack);uc.reg_write(reg.UC_ARM64_REG_LR,returned)
                    stopped=[]
                    def hook(machine,address,size,user):
                        if address==calls[0]:
                            self.assertEqual(machine.reg_read(reg.UC_ARM64_REG_X0),original[0])
                            self.assertEqual(machine.reg_read(reg.UC_ARM64_REG_X1),0 if name.endswith('prepare') else 1)
                            for i in range(9):machine.reg_write(getattr(reg,'UC_ARM64_REG_X'+str(i)),0xdeadbeef)
                            for i in range(8):machine.reg_write(getattr(reg,'UC_ARM64_REG_Q'+str(i)),0xdeadbeef)
                            machine.reg_write(reg.UC_ARM64_REG_LR,address+4)
                            machine.reg_write(reg.UC_ARM64_REG_X0,0 if skip else target)
                            machine.reg_write(reg.UC_ARM64_REG_PC,address+4)
                        elif address in (target,returned):stopped.append(address);machine.emu_stop()
                    uc.hook_add(UC_HOOK_CODE,hook);uc.emu_start(code_at,returned+4,count=100)
                    self.assertEqual(stopped,[returned if skip else target])
                    self.assertEqual(uc.reg_read(reg.UC_ARM64_REG_SP),stack)
                    self.assertEqual(uc.reg_read(reg.UC_ARM64_REG_LR),returned)
                    self.assertEqual(bytes(uc.mem_read(stack,19)),b'original stack args')
                    for i,n in enumerate(original):self.assertEqual(uc.reg_read(getattr(reg,'UC_ARM64_REG_X'+str(i))),n)
                    for i,n in enumerate(floats):self.assertEqual(uc.reg_read(getattr(reg,'UC_ARM64_REG_Q'+str(i))),n)

    def test_packaged_bridge_code_matches_assembled_source(self):
        library=HERE.parent/'android/app/src/main/assets/cloner/libmonke_visual_jobs.so'
        if not library.exists():self.skipTest('build Android library first')
        data=library.read_bytes();s=sections(data)['.text'];text=data[s[4]:s[4]+s[5]]
        for name,code in self.bridges.items():
            call=next(i.address for i in Cs(CS_ARCH_ARM64,CS_MODE_ARM).disasm(code,0) if i.mnemonic=='bl')
            pattern=re.escape(code[:call])+b'.{4}'+re.escape(code[call+4:])
            self.assertEqual(len(re.findall(pattern,text,re.S)),1,name)


if __name__=='__main__':unittest.main()
