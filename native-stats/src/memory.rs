//! Optional bounded RAM reclaim. No kill, global cache drop or swap configuration.
use std::{collections::HashMap,fs,io::Write,time::Instant};
use serde_json::{json,Value};
use monke_proc::trim_policy;
const MB:u64=1024*1024;

#[derive(Default)] pub struct Memory {
    io:Option<(Instant,HashMap<String,u64>)>,
    busy:Option<bool>,
    cursors:HashMap<(u32,u64),usize>,
}
fn disk_times()->HashMap<String,u64> {
    fs::read_to_string("/proc/diskstats").unwrap_or_default().lines().filter_map(|line| {
        let f:Vec<_>=line.split_whitespace().collect();let name=*f.get(2)?;
        if !(name.starts_with("sd") || name.starts_with("vd") || name.starts_with("mmcblk") || name.starts_with("nvme") || name.starts_with("dm-")) {return None}
        Some((name.to_string(),f.get(12)?.parse().ok()?))
    }).collect()
}
fn pressure()->Option<bool> {
    let text=fs::read_to_string("/proc/pressure/io").ok()?;
    let mut found=false;let mut busy=false;
    for line in text.lines() {
        let mut fields=line.split_whitespace();let kind=fields.next()?;
        for f in fields {if let Some(value)=f.strip_prefix("avg10=").and_then(|s|s.parse::<f64>().ok()) {
            found=true;busy|=value>=if kind=="full" {1.0} else {10.0};
        }}
    }
    found.then_some(busy)
}
fn identity(pid:u32)->Option<(u32,u64,u64)> {
    let dir=format!("/proc/{pid}");
    let uid=monke_proc::status_uid(&fs::read_to_string(format!("{dir}/status")).ok()?)?;
    let stat=fs::read_to_string(format!("{dir}/stat")).ok()?;let end=stat.rfind(')')?;
    let f:Vec<_>=stat[end+1..].split_whitespace().collect();
    Some((uid,f.get(19)?.parse().ok()?,f.get(21)?.parse().ok()?))
}
impl Memory {
    pub fn observe(&mut self) {
        let now=Instant::now();let disks=disk_times();
        self.busy=pressure().or_else(|| self.io.as_ref().and_then(|(at,old)| {
            let elapsed=now.duration_since(*at).as_millis();if elapsed<100 {return None}
            let deltas:Vec<_>=disks.iter().filter_map(|(name,t)|old.get(name).and_then(|before|t.checked_sub(*before))).collect();
            (!deltas.is_empty()).then(||deltas.iter().any(|d|*d as u128*100/elapsed>=70))
        }));
        self.io=Some((now,disks));
    }
    pub fn trim(&mut self,request:&Value,processes:&[Value],page:u64)->Value {
        let smart=request["smartPause"].as_bool().unwrap_or(true);
        if smart {
            let memory:HashMap<_,_>=fs::read_to_string("/proc/meminfo").unwrap_or_default().lines().filter_map(|l| {
                let mut f=l.split_whitespace();Some((f.next()?.trim_end_matches(':').to_string(),f.next()?.parse::<u64>().ok()?))
            }).collect();
            if let Some(reason)=trim_policy::pause_reason(memory.get("MemAvailable").copied(),memory.get("MemTotal").copied(),self.busy) {
                return json!({"status":reason});
            }
        }
        let Some((target,budget))=trim_policy::target(request["level"].as_str().unwrap_or("gentle"),request["limitMb"].as_u64().unwrap_or(512)) else {return json!({"status":"Invalid trimming level"})};
        if page==0 {return json!({"status":"Kernel page size unavailable"})}
        let mut candidates=Vec::new();let mut total=0u64;
        for row in processes {
            let Some(pid)=row["pid"].as_u64().and_then(|n|u32::try_from(n).ok()) else {continue};
            let Some(expected)=row["uid"].as_u64() else {continue};
            if let Some((uid,start,rss))=identity(pid) {if uid as u64==expected {total=total.saturating_add(rss.saturating_mul(page));candidates.push((pid,uid,start,rss));}}
        }
        if candidates.is_empty() {return json!({"status":"Client process unavailable to RAM trimming"})}
        if total<=target*MB {return json!({"status":"Below the RAM target"})}
        candidates.sort_by_key(|c|std::cmp::Reverse(c.3));
        let Some((pid,uid,start,before))=candidates.first().copied() else {return json!({"status":"Client process unavailable"})};
        let maps=match fs::read_to_string(format!("/proc/{pid}/maps")) {Ok(m)=>m,Err(_)=>return json!({"status":"RAM trimming blocked: memory maps unavailable"})};
        let all=trim_policy::ranges(&maps,page as usize);
        let cursor=*self.cursors.get(&(pid,start)).unwrap_or(&0);
        let (ranges,next)=trim_policy::select(&all,((total-target*MB).min(budget*MB)) as usize,cursor,page as usize);
        if ranges.is_empty() {return json!({"status":"No eligible private pages to trim"})}
        // Open a stable process handle, then confirm the UID and start time.
        let fd=unsafe {libc::syscall(libc::SYS_pidfd_open,pid,0)} as i32;
        let fd_error=if fd<0 {std::io::Error::last_os_error().raw_os_error().unwrap_or(0)} else {0};
        if identity(pid).map(|i|(i.0,i.1))!=Some((uid,start)) {if fd>=0 {unsafe {libc::close(fd);}}return json!({"status":"Client restarted; trimming skipped"})}
        let mut advised=0u64;let mut backend="process_madvise";let mut error=0;
        if fd>=0 {
            let iov:Vec<_>=ranges.iter().map(|r|libc::iovec{iov_base:r.start as *mut libc::c_void,iov_len:r.len}).collect();
            let n=unsafe {libc::syscall(libc::SYS_process_madvise,fd,iov.as_ptr(),iov.len(),21,0u32)};
            if n>=0 {advised=n as u64;} else {error=std::io::Error::last_os_error().raw_os_error().unwrap_or(0);}
            unsafe {libc::close(fd);}
        } else {error=fd_error;}
        if error!=0 {
            // Android kernels may instead expose the bounded per-process range ABI.
            backend="proc-range";
            for r in &ranges {
                let Ok(mut file)=fs::OpenOptions::new().write(true).open(format!("/proc/{pid}/reclaim")) else {break};
                if identity(pid).map(|i|(i.0,i.1))!=Some((uid,start)) {break}
                if write!(file,"0x{:x} {}",r.start,r.len).is_err() {break}
                advised+=r.len as u64;
            }
            if advised==0 {return json!({"status":format!("RAM trimming unavailable or denied on this kernel ({error})")})}
        }
        if self.cursors.len()>256 {self.cursors.clear();}
        self.cursors.insert((pid,start),next);
        let after=identity(pid).filter(|i|i.0==uid && i.1==start).map(|i|i.2).unwrap_or(before);
        json!({"status":format!("Requested {} MB; RSS fell {} MB ({backend})",advised/MB,before.saturating_sub(after)*page/MB),"advisedBytes":advised,"rssDropBytes":before.saturating_sub(after)*page})
    }
}
