use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const LEASE_MS: u64 = 6_000;
pub const DEFAULT_INTERVAL_NS: u64 = 16_666_667;
pub const BACKGROUND_INTERVAL_NS: u64 = 66_666_667;

pub struct Policy {
    expires: AtomicU64,
    attached: AtomicBool,
    failed: AtomicBool,
}
impl Policy {
    pub const fn new() -> Self {
        Self { expires: AtomicU64::new(0), attached: AtomicBool::new(false), failed: AtomicBool::new(false) }
    }
    pub fn attached(&self, _: u64) { self.attached.store(true, Ordering::Release); }
    pub fn mode(&self, background: bool, lease: u64, now: u64) {
        self.expires.store(if background { now.saturating_add(lease.min(LEASE_MS)) } else { 0 }, Ordering::Release);
    }
    pub fn failed(&self) -> bool { self.failed.load(Ordering::Acquire) }
    pub fn fail(&self) { self.failed.store(true, Ordering::Release); self.expires.store(0, Ordering::Release); }
    pub fn ready(&self, _: u64) -> bool {
        !self.failed() && self.attached.load(Ordering::Acquire)
    }
    pub fn reduced(&self, now: u64) -> bool { self.ready(now) && now < self.expires.load(Ordering::Acquire) }
    pub fn prepare(&self, now: u64) -> bool { self.reduced(now) }
}

/// A skipped preparation must be paired with a skipped draw, even if normal mode
/// is requested between them. Normal preparation likewise always gets its draw.
pub struct Pairing { pending: Vec<(usize, bool, u64)> }
impl Pairing {
    pub fn new() -> Self { Self { pending: Vec::with_capacity(4) } }
    pub fn prepare(&mut self, object: usize, skip: bool) -> Result<(), ()> {
        self.prepare_timed(object,skip,0)
    }
    pub fn prepare_timed(&mut self, object: usize, skip: bool, deadline: u64) -> Result<(), ()> {
        if self.pending.iter().any(|p| p.0 == object) || self.pending.len() >= 16 { return Err(()); }
        self.pending.push((object, skip, deadline)); Ok(())
    }
    pub fn draw(&mut self, object: usize) -> Option<bool> {
        self.draw_timed(object).map(|p|p.0)
    }
    pub fn draw_timed(&mut self, object: usize) -> Option<(bool,u64)> {
        let p=self.pending.iter().rposition(|p| p.0==object)?;
        let (_,skip,deadline)=self.pending.remove(p);Some((skip,deadline))
    }
    pub fn discard_normal(&mut self, object: usize) -> bool {
        if let Some(p)=self.pending.iter().position(|p|p.0==object && !p.1) {self.pending.remove(p);true} else {false}
    }
}

pub fn learned_interval(previous: u64, observed: u64) -> u64 {
    // Ignore pauses/rejoins; bounded pacing replaces lost GPU backpressure.
    if !(4_000_000..=200_000_000).contains(&observed) { return previous; }
    ((previous.saturating_mul(7) + observed) / 8).clamp(DEFAULT_INTERVAL_NS, 66_666_667)
}

#[cfg(target_os="android")]
mod android;

#[cfg(test)]
mod tests {
    use super::*;
    fn warm() -> Policy { let p=Policy::new();p.attached(0);p }
    #[test] fn no_timed_or_frame_count_warmup_after_attach() {
        let p=Policy::new();p.mode(true,6000,0);assert!(!p.prepare(0));
        p.attached(0);assert!(p.prepare(0));
    }
    #[test] fn lease_expiry_and_normal_mode_restore() {
        let p=warm();p.mode(true,u64::MAX,40000);assert!(p.prepare(45999));assert!(!p.prepare(46000));
        p.mode(true,6000,50000);assert!(p.prepare(50000));p.mode(false,6000,50001);assert!(!p.prepare(50001));
    }
    #[test] fn failure_stays_normal() { let p=warm();p.fail();p.mode(true,6000,40000);assert!(!p.prepare(40000)); }
    #[test] fn restoration_and_enable_mid_pair_are_balanced() {
        let mut p=Pairing::new();p.prepare(1,true).unwrap();assert_eq!(p.draw(1),Some(true));
        p.prepare(1,false).unwrap();assert_eq!(p.draw(1),Some(false));assert_eq!(p.draw(1),None);
    }
    #[test] fn nested_views_keep_their_own_decisions() {
        let mut p=Pairing::new();p.prepare(1,true).unwrap();p.prepare(2,false).unwrap();
        assert_eq!(p.draw(2),Some(false));assert_eq!(p.draw(1),Some(true));
    }
    #[test] fn mismatch_does_not_discard_pending_skipped_frames() {
        let mut p=Pairing::new();p.prepare(1,true).unwrap();assert!(p.prepare(1,false).is_err());assert_eq!(p.draw(1),Some(true));
        for n in 0..16 {p.prepare(n,true).unwrap();}assert!(p.prepare(17,false).is_err());
        for n in 0..16 {assert_eq!(p.draw(n),Some(true));}
    }
    #[test] fn pacing_is_bounded_and_ignores_long_pauses() {
        let p=learned_interval(DEFAULT_INTERVAL_NS,30_000_000);assert!(p>DEFAULT_INTERVAL_NS);
        assert_eq!(learned_interval(p,5_000_000_000),p);
        assert_eq!(learned_interval(DEFAULT_INTERVAL_NS,4_000_000),DEFAULT_INTERVAL_NS);
        assert_eq!(learned_interval(66_666_667,200_000_000),66_666_667);
    }
    #[test] fn nested_views_keep_independent_pacing_deadlines() {
        let mut p=Pairing::new();p.prepare_timed(1,true,500).unwrap();p.prepare_timed(2,true,700).unwrap();
        assert_eq!(p.draw_timed(2),Some((true,700)));assert_eq!(p.draw_timed(1),Some((true,500)));
    }
    #[test] fn installation_cleanup_cannot_drop_a_skipped_pair() {
        let mut p=Pairing::new();p.prepare(1,false).unwrap();assert!(p.discard_normal(1));
        p.prepare(1,true).unwrap();assert!(!p.discard_normal(1));assert_eq!(p.draw(1),Some(true));
    }
}
