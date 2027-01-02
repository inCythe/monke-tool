//! Local stats and optional bounded-reclaim broker, authenticated to Monke's UID.
use std::{collections::HashSet, fs, io::{BufRead,BufReader,Write}, os::unix::{fs::{MetadataExt,PermissionsExt}, net::{UnixListener,UnixStream}, io::AsRawFd}, path::Path, time::Duration};
use serde_json::{json,Value};
mod memory;

fn peer(fd: i32)->Option<u32> {
    let mut c:libc::ucred=unsafe {std::mem::zeroed()}; let mut n=std::mem::size_of_val(&c) as libc::socklen_t;
    if unsafe {libc::getsockopt(fd,libc::SOL_SOCKET,libc::SO_PEERCRED,&mut c as *mut _ as *mut _,&mut n)}!=0 {None} else {Some(c.uid)}
}
fn sample(request:&Value,memory:&mut memory::Memory)->Value {
    let uids=monke_proc::requested_uids(request);
    fn actual_uid(path:&Path)->Option<u32> {
        let uid=fs::metadata(path).ok()?.uid();
        if uid!=0 {return Some(uid)}
        // Non-dumpable Android apps can expose root-owned proc inodes.
        monke_proc::status_uid(&fs::read_to_string(path.join("status")).ok()?)
    }
    let mut rows=Vec::new();let mut denied=HashSet::new();
    if !uids.is_empty() { if let Ok(entries)=fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let Ok(pid)=entry.file_name().to_string_lossy().parse::<u32>() else {continue};
            let path=entry.path();
            let Some(uid)=actual_uid(&path) else {continue};
            if !uids.contains(&uid) {continue}
            if let Ok(stat)=fs::read_to_string(path.join("stat")) {
                // Recheck identity after reading to avoid attributing a reused PID.
                if actual_uid(&path)==Some(uid) {
                    rows.push(json!({"pid":pid,"uid":uid,"stat":stat}));
                }
            } else if path.exists() {denied.insert(uid);}
        }
    }
    }
    if request["memoryObserve"].as_bool()==Some(true) || request["trim"].is_object() {memory.observe();}
    let page=unsafe {libc::sysconf(libc::_SC_PAGESIZE)};
    let trim=if request["trim"].is_object() {
        if uids.len()==1 {memory.trim(&request["trim"],&rows,page.max(0) as u64)} else {json!({"status":"Trimming requires one client UID"})}
    } else {Value::Null};
    json!({"processes":rows,"denied":denied,"hz":unsafe {libc::sysconf(libc::_SC_CLK_TCK)},"page":page,"trim":trim})
}
fn serve(mut stream:UnixStream,uid:u32) {
    if peer(stream.as_raw_fd())!=Some(uid) {return}
    let _=stream.set_read_timeout(Some(Duration::from_secs(35)));
    let _=stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(copy)=stream.try_clone() else {return};
    let mut reader=BufReader::new(copy);
    let mut memory=memory::Memory::default();
    loop {
        let mut line=String::new();
        // A bounded request, even from the authorized caller.
        let read=std::io::Read::take(&mut reader,16385).read_line(&mut line);
        if !matches!(read,Ok(1..=16384)) || !line.ends_with('\n') {break}
        let Ok(request)=serde_json::from_str::<Value>(&line) else {break};
        let mut response=sample(&request,&mut memory).to_string();response.push('\n');
        if stream.write_all(response.as_bytes()).is_err() {break}
    }
}
fn main() {
    let a:Vec<_>=std::env::args().collect();
    if a.len()!=3 || unsafe {libc::geteuid()}!=0 {return}
    let Ok(uid)=a[2].parse::<u32>() else {return};
    if uid<10000 || !a[1].starts_with("/data/user/") && !a[1].starts_with("/data/data/") {return}
    let path=Path::new(&a[1]);
    // The enclosing private directory belongs to the authorized app.
    if !path.parent().and_then(|p|fs::metadata(p).ok()).is_some_and(|m|m.uid()==uid) {return}
    let _=fs::remove_file(path);
    let Ok(listener)=UnixListener::bind(path) else {return};
    unsafe {libc::chown(std::ffi::CString::new(a[1].as_str()).unwrap().as_ptr(),uid,uid);}
    let _=fs::set_permissions(path,fs::Permissions::from_mode(0o600));
    // No client or an idle UI: exit rather than retaining a broker indefinitely.
    let _=listener.set_nonblocking(true);
    let start=std::time::Instant::now();
    while start.elapsed()<Duration::from_secs(30) {
        match listener.accept() {Ok((stream,_))=>{serve(stream,uid);break},Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>std::thread::sleep(Duration::from_millis(100)),Err(_)=>break}
    }
    let _=fs::remove_file(path);
}
