//! Keep stage timings from the same start-to-start interval as pump_gap_us.
//! The time outside pump includes waiting, scheduling and input dispatch.
#[derive(Default)]
pub(crate) struct VideoWork {
    pub assemble_us: u64,
    pub inspect_us: u64,
    pub bytes: usize,
    pub idrs: usize,
    pub repairs: usize,
    pub repair_misses: usize,
}

#[derive(Default)]
pub(crate) struct RtcCycle {
    pub total_us: u64,
    pub send_us: u64,
    pub receive_us: u64,
    pub media_us: u64,
    pub datagrams: usize,
    pub budget_hit: bool,
    pub video: VideoWork,
}

#[derive(Default)]
pub(crate) struct RtcWindow {
    pub gap_us: u64,
    peak: RtcCycle,
    slow: usize,
    budget_hits: usize,
    max_batch: usize,
    max_assemble_us: u64,
    max_inspect_us: u64,
    idrs: usize,
    repairs: usize,
    repair_misses: usize,
}

impl RtcWindow {
    pub fn observe(&mut self, gap_us: u64, cycle: RtcCycle) {
        self.slow += usize::from(gap_us >= 30_000);
        self.budget_hits += usize::from(cycle.budget_hit);
        self.max_batch = self.max_batch.max(cycle.datagrams);
        self.max_assemble_us = self.max_assemble_us.max(cycle.video.assemble_us);
        self.max_inspect_us = self.max_inspect_us.max(cycle.video.inspect_us);
        self.idrs += cycle.video.idrs;
        self.repairs += cycle.video.repairs;
        self.repair_misses += cycle.video.repair_misses;
        if gap_us > self.gap_us {
            self.gap_us = gap_us;
            self.peak = cycle;
        }
    }

    pub fn report(&self, seconds: u64, udp_gap: u64) -> String {
        let p = &self.peak;
        // Assembly/inspection are nested in media. All stage times are wall time.
        format!(concat!(
            "t_s={} gap_us={} outside_us={} send_us={} receive_us={} media_us={} other_us={} ",
            "datagrams={} au_bytes={} idrs={} assemble_us={} inspect_us={} ",
            "slow_cycles={} budget_hits={} max_batch={} max_assemble_us={} max_inspect_us={} window_idrs={} udp_gap_us={} repaired={} repair_misses={}"
        ), seconds, self.gap_us, self.gap_us.saturating_sub(p.total_us), p.send_us,
            p.receive_us, p.media_us, p.total_us.saturating_sub(p.send_us+p.receive_us+p.media_us),
            p.datagrams, p.video.bytes, p.video.idrs, p.video.assemble_us, p.video.inspect_us,
            self.slow, self.budget_hits, self.max_batch, self.max_assemble_us,
            self.max_inspect_us, self.idrs, udp_gap, self.repairs, self.repair_misses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peak_distinguishes_work_from_wait_and_preserves_correlated_stages() {
        let mut w = RtcWindow::default();
        w.observe(30_000, RtcCycle {total_us: 29_900, datagrams: 32, budget_hit: true,
            video: VideoWork {idrs: 1, assemble_us: 1500, ..Default::default()}, ..Default::default()});
        w.observe(60_000, RtcCycle {total_us: 6_000, send_us: 500, receive_us: 3000,
            media_us: 1500, datagrams: 3, ..Default::default()});
        w.observe(1000, RtcCycle::default());
        let line = w.report(42, 64000);
        assert!(line.contains("outside_us=54000 send_us=500 receive_us=3000 media_us=1500 other_us=1000"));
        assert!(line.contains("datagrams=3 au_bytes=0 idrs=0 assemble_us=0"));
        assert!(line.contains("slow_cycles=2 budget_hits=1 max_batch=32 max_assemble_us=1500"));
        assert!(line.contains("window_idrs=1 udp_gap_us=64000"));
    }
}
