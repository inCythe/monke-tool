use super::{learned_interval, Pairing, Policy, DEFAULT_INTERVAL_NS, BACKGROUND_INTERVAL_NS};
use jni::{objects::JClass, sys::{jboolean,jlong,jstring}, JNIEnv};
use std::{cell::RefCell, ffi::{c_void,CStr}, sync::{atomic::{AtomicBool,AtomicU32,AtomicU64,AtomicUsize,Ordering},Mutex,OnceLock}, time::{Duration,Instant}};

static POLICY: Policy=Policy::new();
static ORIGIN: OnceLock<Instant>=OnceLock::new();
static ATTACHED: AtomicBool=AtomicBool::new(false);
static ERROR: AtomicU32=AtomicU32::new(0);
static INSTALL: Mutex<()>=Mutex::new(());
static PREPARE_CALLS: AtomicU64=AtomicU64::new(0);
static DRAW_CALLS: AtomicU64=AtomicU64::new(0);
static SKIPPED_PREPARE: AtomicU64=AtomicU64::new(0);
static SKIPPED_DRAW: AtomicU64=AtomicU64::new(0);
static PAIR_FAULTS: AtomicU64=AtomicU64::new(0);
static ORIGINAL_PREPARE: AtomicUsize=AtomicUsize::new(0);
static ORIGINAL_DRAW: AtomicUsize=AtomicUsize::new(0);

struct Profile {build:[u8;20],vtable:usize,prepare:usize,draw:usize}
include!(concat!(env!("OUT_DIR"),"/profiles.rs"));

fn nanos()->u64 { ORIGIN.get_or_init(Instant::now).elapsed().as_nanos().min(u64::MAX as u128) as u64 }
fn now()->u64 { nanos()/1_000_000 }
fn fail(code:u32) { ERROR.store(code,Ordering::Release);POLICY.fail(); }

struct ThreadState { pairing:Pairing, last_normal:Option<u64>, interval:u64, initialized:Vec<usize> }
impl ThreadState {
    fn new()->Self {Self {pairing:Pairing::new(),last_normal:None,interval:DEFAULT_INTERVAL_NS,initialized:Vec::new()}}
}
thread_local! {static THREAD:RefCell<ThreadState>=RefCell::new(ThreadState::new());}

/// The assembly bridges save all AAPCS64 argument registers before this call.
/// Return zero to omit a void visual method, or its original entry to tail-call.
#[no_mangle]
extern "C" fn monke_visual_decide(object:usize,kind:usize)->usize {
    let stamp=nanos();
    if kind==0 {
        PREPARE_CALLS.fetch_add(1,Ordering::Relaxed);
        let mut skip=POLICY.prepare(stamp/1_000_000);
        THREAD.with(|state| {
            let mut state=state.borrow_mut();
            // Only the first complete pair initializes a newly encountered view.
            // There is no elapsed-time/game-state warm-up.
            if !state.initialized.contains(&object) {
                skip=false;state.pairing.discard_normal(object);
            }
            if !skip {
                if let Some(previous)=state.last_normal {state.interval=learned_interval(state.interval,stamp.saturating_sub(previous));}
                state.last_normal=Some(stamp);
            }
            let deadline=stamp.saturating_add(state.interval.max(BACKGROUND_INTERVAL_NS));
            if state.pairing.prepare_timed(object,skip,deadline).is_err() {
                PAIR_FAULTS.fetch_add(1,Ordering::Relaxed);fail(7);
                skip=false;
            }
        });
        if skip {SKIPPED_PREPARE.fetch_add(1,Ordering::Relaxed);0} else {ORIGINAL_PREPARE.load(Ordering::Acquire)}
    } else {
        DRAW_CALLS.fetch_add(1,Ordering::Relaxed);
        let (skip,wait)=THREAD.with(|state| {
            let mut state=state.borrow_mut();
            let known=state.initialized.contains(&object);
            let result=match state.pairing.draw_timed(object) {
                Some((skip,deadline))=>(skip,deadline.saturating_sub(stamp)),
                None=>{
                    if known {PAIR_FAULTS.fetch_add(1,Ordering::Relaxed);fail(8);}
                    (false,0)
                }
            };
            if !known {
                if state.initialized.len()>=16 {fail(7);} else {state.initialized.push(object);}
            }
            result
        });
        if skip {
            // Replace lost graphics backpressure. No busy-spin or process pause.
            // A restore request takes effect on the next complete prepare/draw pair.
            if wait>0 {std::thread::sleep(Duration::from_nanos(wait.min(66_666_667)));}
            SKIPPED_DRAW.fetch_add(1,Ordering::Relaxed);0
        } else {ORIGINAL_DRAW.load(Ordering::Acquire)}
    }
}

// Transparent forwarding includes x8 (indirect-result register), FP/SIMD args,
// original SP/stack arguments and LR. x16 is a caller-saved branch scratch.
core::arch::global_asm!(r#"
    .text
    .macro bridge name, kind
    .global \name
    .hidden \name
    .type \name, %function
\name:
    .inst 0xd503245f
    sub sp, sp, #224
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x30, [sp, #64]
    stp q0, q1, [sp, #80]
    stp q2, q3, [sp, #112]
    stp q4, q5, [sp, #144]
    stp q6, q7, [sp, #176]
    mov x1, #\kind
    bl monke_visual_decide
    mov x16, x0
    ldp q0, q1, [sp, #80]
    ldp q2, q3, [sp, #112]
    ldp q4, q5, [sp, #144]
    ldp q6, q7, [sp, #176]
    ldp x8, x30, [sp, #64]
    ldp x6, x7, [sp, #48]
    ldp x4, x5, [sp, #32]
    ldp x2, x3, [sp, #16]
    ldp x0, x1, [sp, #0]
    add sp, sp, #224
    cbz x16, 1f
    br x16
1:  ret
    .size \name, .-\name
    .endm
    bridge monke_visual_prepare, 0
    bridge monke_visual_draw, 1
"#);
extern "C" {fn monke_visual_prepare();fn monke_visual_draw();}

struct Image {base:usize,phdr:*const libc::Elf64_Phdr,count:usize}
unsafe extern "C" fn find_image(info:*mut libc::dl_phdr_info,_:usize,data:*mut c_void)->i32 {
    let info=&*info;
    if !info.dlpi_name.is_null() && CStr::from_ptr(info.dlpi_name).to_bytes().ends_with(b"/libroblox.so") {
        *(data as *mut Option<Image>)=Some(Image {base:info.dlpi_addr as usize,phdr:info.dlpi_phdr,count:info.dlpi_phnum as usize});return 1;
    }
    0
}
unsafe fn build_profile(image:&Image)->Option<&'static Profile> {
    for ph in std::slice::from_raw_parts(image.phdr,image.count) {
        if ph.p_type!=libc::PT_NOTE || ph.p_memsz>65536 {continue;}
        let bytes=std::slice::from_raw_parts((image.base+ph.p_vaddr as usize) as *const u8,ph.p_memsz as usize);
        let mut p=0;
        while p+12<=bytes.len() {
            let names=u32::from_le_bytes(bytes[p..p+4].try_into().unwrap()) as usize;
            let desc=u32::from_le_bytes(bytes[p+4..p+8].try_into().unwrap()) as usize;
            let kind=u32::from_le_bytes(bytes[p+8..p+12].try_into().unwrap());
            let name=p+12;let value=name+(names+3)/4*4;let end=value+(desc+3)/4*4;
            if end>bytes.len() {break;}
            if kind==3 && names==4 && &bytes[name..name+4]==b"GNU\0" {
                return PROFILES.iter().find(|p|desc==20 && bytes[value..value+20]==p.build);
            }
            p=end;
        }
    }
    None
}

fn attach() {
    if ATTACHED.load(Ordering::Acquire) || POLICY.failed() {return;}
    let Ok(_lock)=INSTALL.lock() else {fail(9);return;};
    if ATTACHED.load(Ordering::Acquire) {return;}
    unsafe {
        let mut image=None;libc::dl_iterate_phdr(Some(find_image),&mut image as *mut _ as *mut c_void);
        let Some(image)=image else {return;};
        let Some(profile)=build_profile(&image) else {fail(1);return;};
        let first=image.base+profile.vtable+17*8;
        let relro=std::slice::from_raw_parts(image.phdr,image.count).iter().any(|p|p.p_type==libc::PT_GNU_RELRO && first>=image.base+p.p_vaddr as usize && first+16<=image.base+(p.p_vaddr+p.p_memsz) as usize);
        if !relro {fail(2);return;}
        let p=&*(first as *const AtomicUsize);let d=&*((first+8) as *const AtomicUsize);
        if p.load(Ordering::Acquire)!=image.base+profile.prepare || d.load(Ordering::Acquire)!=image.base+profile.draw {fail(3);return;}
        let pagesize=libc::sysconf(libc::_SC_PAGESIZE);
        if pagesize<=0 || !(pagesize as usize).is_power_of_two() {fail(4);return;}
        let size=pagesize as usize;let page=first & !(size-1);let length=((first+16+size-1)&!(size-1))-page;
        if libc::mprotect(page as *mut c_void,length,libc::PROT_READ|libc::PROT_WRITE)!=0 {fail(5);return;}
        ORIGINAL_PREPARE.store(image.base+profile.prepare,Ordering::Release);ORIGINAL_DRAW.store(image.base+profile.draw,Ordering::Release);
        p.store(monke_visual_prepare as *const () as usize,Ordering::Release);
        d.store(monke_visual_draw as *const () as usize,Ordering::Release);
        if libc::mprotect(page as *mut c_void,length,libc::PROT_READ)!=0 {
            p.store(image.base+profile.prepare,Ordering::Release);d.store(image.base+profile.draw,Ordering::Release);
            libc::mprotect(page as *mut c_void,length,libc::PROT_READ);fail(6);return;
        }
        POLICY.attached(now());ATTACHED.store(true,Ordering::Release);
    }
}

fn status()->String {
    let mut time=libc::timespec {tv_sec:0,tv_nsec:0};
    let cpu=unsafe {if libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID,&mut time)==0 {(time.tv_sec as u64)*1000+(time.tv_nsec as u64)/1_000_000} else {0}};
    let stamp=now();
    format!("{{\"api\":2,\"kind\":\"visual-jobs\",\"attached\":{},\"errorCode\":{},\"prepareCalls\":{},\"drawCalls\":{},\"skippedPrepare\":{},\"skippedDraw\":{},\"pairFaults\":{},\"ready\":{},\"reduced\":{},\"unsupported\":{},\"processCpuMs\":{},\"sampleUptimeMs\":{},\"pid\":{}}}",
        ATTACHED.load(Ordering::Acquire),ERROR.load(Ordering::Acquire),PREPARE_CALLS.load(Ordering::Relaxed),DRAW_CALLS.load(Ordering::Relaxed),
        SKIPPED_PREPARE.load(Ordering::Relaxed),SKIPPED_DRAW.load(Ordering::Relaxed),PAIR_FAULTS.load(Ordering::Relaxed),POLICY.ready(stamp),POLICY.reduced(stamp),POLICY.failed(),cpu,stamp,unsafe {libc::getpid()})
}
#[no_mangle]
pub extern "system" fn Java_astral_render_RenderControl_nativeMode(env:JNIEnv,_:JClass,background:jboolean,lease:jlong)->jstring {
    attach();POLICY.mode(background!=0,lease.max(0) as u64,now());
    env.new_string(status()).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
#[no_mangle]
pub extern "system" fn Java_astral_render_RenderControl_nativeStatus(env:JNIEnv,_:JClass)->jstring {
    attach();env.new_string(status()).map(|s|s.into_raw()).unwrap_or(std::ptr::null_mut())
}
