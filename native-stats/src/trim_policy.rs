//! Bounded reclaim policy. No memory contents are read or modified here.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Range {pub start:usize,pub len:usize}

pub fn ranges(maps:&str,page:usize)->Vec<Range> {
    if page==0 {return Vec::new()}
    maps.lines().filter_map(|line| {
        let mut f=line.split_whitespace();let address=f.next()?;let permissions=f.next()?.as_bytes();
        if permissions.len()!=4 || permissions[0]!=b'r' || permissions[2]==b'x' || permissions[3]!=b'p' {return None}
        for _ in 0..3 {f.next()?;}
        let path=f.next().unwrap_or("");
        if path.starts_with("/dev/") || (path.starts_with('[') && path.contains("stack")) || path=="[vvar]" || path=="[vdso]" || path=="[vectors]" {return None}
        let (a,b)=address.split_once('-')?;
        let start=usize::from_str_radix(a,16).ok()?;let end=usize::from_str_radix(b,16).ok()?;
        let len=end.checked_sub(start)?;
        (start>0 && len>0 && start%page==0 && len%page==0).then_some(Range{start,len})
    }).collect()
}

/// Visits up to sixteen private, non-executable ranges; rotate across cycles.
pub fn select(all:&[Range],budget:usize,cursor:usize,page:usize)->(Vec<Range>,usize) {
    let total=all.iter().fold(0usize,|n,r|n.saturating_add(r.len));
    if total==0 || page==0 {return (Vec::new(),0)}
    let origin=(cursor%total)/page*page;let mut skip=origin;let mut left=(budget/page*page).min(total);let mut chosen=Vec::new();
    for r in all.iter().chain(all.iter()) {
        if skip>=r.len {skip-=r.len;continue}
        let len=(r.len-skip).min(left);
        if len>0 {chosen.push(Range{start:r.start+skip,len});left-=len;}
        skip=0;
        if left==0 || chosen.len()>=16 {break}
        // A cycle never advises more than the eligible address space.
        if chosen.iter().map(|r|r.len).sum::<usize>()>=total {break}
    }
    let visited=chosen.iter().map(|r|r.len).sum::<usize>();
    (chosen,(origin+visited)%total)
}

pub fn target(level:&str,custom:u64)->Option<(u64,u64)> {
    match level {"gentle"=>Some((1024,16)),"balanced"=>Some((768,32)),"strong"=>Some((512,64)),"custom"=>Some((custom.clamp(128,16384),32)),_=>None}
}

/// Inputs use KiB, as reported by /proc/meminfo. Unknown telemetry pauses work.
pub fn pause_reason(available:Option<u64>,total:Option<u64>,busy:Option<bool>)->Option<&'static str> {
    match (available,total) {
        (Some(a),Some(t)) if t>0 && a>=(t/10).max(256*1024)=>{},
        (Some(_),Some(t)) if t>0=>return Some("Paused: available memory is low"),
        _=>return Some("Paused: memory information unavailable"),
    }
    match busy {Some(false)=>None,Some(true)=>Some("Paused: storage is busy"),None=>Some("Paused: waiting for storage information")}
}

#[cfg(test)] mod tests {
    use super::*;
    #[test] fn excludes_executable_shared_device_and_stack_memory() {
        let maps="1000-9000 rw-p 0 00:00 0 [heap]\n9000-a000 r-xp 0 00:00 0 code\na000-b000 rw-s 0 00:00 0 shared\nb000-c000 rw-p 0 00:00 0 /dev/ashmem/gpu\nc000-d000 rw-p 0 00:00 0 [stack]\nd000-f000 r--p 0 00:00 0 cache";
        assert_eq!(ranges(maps,4096),vec![Range{start:0x1000,len:0x8000},Range{start:0xd000,len:0x2000}]);
    }
    #[test] fn budgets_are_page_aligned_and_rotate_without_crossing_mapping_bounds() {
        let all=vec![Range{start:0x1000,len:0x4000},Range{start:0x9000,len:0x2000}];
        let (a,c)=select(&all,0x3001,0,4096);assert_eq!(a,vec![Range{start:0x1000,len:0x3000}]);
        let (b,_)=select(&all,0x3000,c,4096);assert_eq!(b,vec![Range{start:0x4000,len:0x1000},Range{start:0x9000,len:0x2000}]);
        assert!(select(&all,1,0,4096).0.is_empty());
        assert_eq!(select(&all,0x100000,c,4096).0.iter().map(|r|r.len).sum::<usize>(),0x6000);
    }
    #[test] fn target_is_soft_and_reclaim_batch_stays_bounded() {
        assert_eq!(target("custom",1),Some((128,32)));assert_eq!(target("strong",0),Some((512,64)));assert_eq!(target("unknown",512),None);
    }
    #[test] fn smart_pause_requires_known_healthy_memory_and_idle_storage() {
        assert_eq!(pause_reason(Some(1024*1024),Some(8*1024*1024),Some(false)),None);
        assert_eq!(pause_reason(Some(128*1024),Some(8*1024*1024),Some(false)),Some("Paused: available memory is low"));
        assert_eq!(pause_reason(Some(1024*1024),Some(8*1024*1024),Some(true)),Some("Paused: storage is busy"));
        assert!(pause_reason(Some(1024*1024),Some(8*1024*1024),None).is_some());
        assert!(pause_reason(None,None,Some(false)).is_some());
    }
}
