//! One AVC access unit. Keep payload handles in sequence order, with the
//! first arrival as a fixed origin so u16 rollover works even during repair.
use bytes::Bytes;
use rtc::rtp::{Packet, codec::h264::H264Packet, packetizer::Depacketizer};
use std::time::{Duration, Instant};

const MAX_AU: usize = 2 * 1024 * 1024;
const PREFIX: &[u8] = &[0, 0, 0, 1];

// Only a tracked repair may borrow a second future timestamp, within
// the caller's existing shared packet limit. Preserve order across wrap.
pub(super) fn future_index(held:&[Packet], ts:u32, repairing:bool)->Option<usize> {
    let Some(first)=held.first().map(|p|p.header.timestamp) else{return Some(0);};
    let last=held.last()?.header.timestamp;
    if first!=ts && (!repairing || (last!=first && last!=ts)) {return None;}
    if last!=ts && last.wrapping_sub(ts)<(1<<31) {
        return Some(held.partition_point(|p|p.header.timestamp==ts));
    }
    Some(held.len())
}

pub(super) struct PendingVideoFrame {
    pub timestamp: u32,
    pub first_packet_at: Instant,
    pub marker: Option<u16>,
    pub invalid: bool,
    pub repair: Option<Duration>,
    origin: u16,
    packets: Vec<(i16, Bytes)>,
    payload_bytes: usize,
}

#[derive(Debug, PartialEq)]
pub(super) enum FrameAssembly {
    Pending,
    Complete { data: Vec<u8>, marker_sequence: u16 },
    Invalid,
}

impl PendingVideoFrame {
    pub fn new(packet: Packet) -> Self {
        let mut frame = Self {
            timestamp: packet.header.timestamp,
            first_packet_at: Instant::now(),
            origin: packet.header.sequence_number,
            marker: None,
            invalid: false,
            repair: None,
            packets: Vec::new(),
            payload_bytes: 0,
        };
        frame.insert(packet);
        frame
    }

    // Restrict extra lookahead to a known hole in this frame. When the
    // marker itself is missing, the next timestamp bounds its sequence range.
    pub fn allow_repair(&mut self, expected: Option<u16>, next: u16,
                        missing: &[(u16,Instant,bool)], base_ms:u64,
                        rtt_us:Option<u64>, jitter_us:u64) {
        if self.repair.is_some() || self.invalid { return; }
        let Some(first) = expected else { return; };
        let end = self.marker.map_or(next, |m|m.wrapping_add(1));
        let span = end.wrapping_sub(first);
        if span==0 || span>=32768 {return;}
        if let Some((_,at,_))=missing.iter().find(|(seq,_,_)|seq.wrapping_sub(first)<span) {
            let gap_at = at.saturating_duration_since(self.first_packet_at).as_millis() as u64;
            self.repair = crate::streaming::policy::cloud_repair_ms(base_ms,gap_at,rtt_us,jitter_us)
                .map(Duration::from_millis);
        }
    }

    pub fn can_wait(&self, grace:Duration)->bool {
        self.first_packet_at.elapsed() < self.repair.unwrap_or_default().max(grace)
    }

    pub fn insert(&mut self, packet: Packet) {
        let seq = packet.header.sequence_number;
        let offset = seq.wrapping_sub(self.origin) as i16;
        let index = if self.packets.last().is_none_or(|p| offset > p.0) {
            self.packets.len()
        } else {
            match self.packets.binary_search_by_key(&offset, |p| p.0) {
                Ok(_) => return, // Retransmission; keep first payload and marker.
                Err(i) => i,
            }
        };
        self.payload_bytes = self.payload_bytes.saturating_add(packet.payload.len());
        // Allow two FU-A header bytes per fragment in addition to the AU cap.
        if self.packets.len() >= 32767 || self.payload_bytes > MAX_AU + 2 * 32767 {
            self.invalid = true;
            return;
        }
        if packet.header.marker && self.marker.replace(seq).is_some() {
            self.invalid = true;
            return;
        }
        self.packets.insert(index, (offset, packet.payload));
    }

    pub fn assemble(&self, expected: Option<u16>, strict: bool) -> FrameAssembly {
        if self.invalid { return FrameAssembly::Invalid; }
        let Some(marker_sequence) = self.marker else { return FrameAssembly::Pending; };
        let (first, payload) = &self.packets[0];
        let start = self.origin.wrapping_add_signed(*first);
        let last = self.packets.last().unwrap().0;
        // Sorted, unique offsets: count proves there are no holes. Never
        // depacketize a prefix while waiting for a late packet or NACK.
        if expected.is_some_and(|seq| start != seq)
            || self.origin.wrapping_add_signed(last) != marker_sequence
            || i32::from(last) - i32::from(*first) + 1 != self.packets.len() as i32
            || !H264Packet::default().is_partition_head(payload)
        {
            return FrameAssembly::Pending;
        }
        match self.annex_b(strict) {
            Some(data) => FrameAssembly::Complete { data, marker_sequence },
            None => FrameAssembly::Invalid,
        }
    }

    fn annex_b(&self, strict: bool) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let estimate = self.payload_bytes + 4 * self.packets.len();
        data.try_reserve_exact(estimate.clamp(2048, MAX_AU) + 80).ok()?;
        let mut fragments = crate::streaming::policy::FuIntegrity::default();
        let mut home_fu = H264Packet::default();
        for (_, payload) in &self.packets {
            let kind = payload.first()? & 31;
            if payload.len() < 2 || (payload.len() == 2 && kind != 9)
                || (strict && !fragments.observe(payload))
            {
                return None;
            }
            match kind {
                1..=23 => {
                    append(&mut data, PREFIX)?;
                    append(&mut data, payload)?;
                }
                24 => {
                    let mut rest = &payload[1..];
                    while !rest.is_empty() {
                        let size = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
                        if size == 0 { return None; }
                        append(&mut data, PREFIX)?;
                        append(&mut data, rest.get(2..2 + size)?)?;
                        rest = &rest[2 + size..];
                    }
                }
                // Cloud validates the entire fragment chain, including NRI
                // and type. Write each fragment straight into the final AU.
                28 if strict => {
                    if payload[1] & 0x80 != 0 {
                        append(&mut data, PREFIX)?;
                        append(&mut data, &[(payload[0] & 0x60) | (payload[1] & 31)])?;
                    }
                    append(&mut data, &payload[2..])?;
                }
                // Home retains its original non-strict FU-A behavior.
                28 => append(&mut data, &home_fu.depacketize(payload).ok()?)?,
                _ => return None,
            }
        }
        fragments.complete().then_some(data)
    }
}

fn append(data: &mut Vec<u8>, part: &[u8]) -> Option<()> {
    if part.len() > MAX_AU - data.len() { return None; }
    data.try_reserve(part.len()).ok()?;
    data.extend_from_slice(part);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(seq: u16, marker: bool, bytes: &[u8]) -> Packet {
        let mut p = Packet::default();
        p.header.sequence_number = seq;
        p.header.marker = marker;
        p.payload = Bytes::copy_from_slice(bytes);
        p
    }

    #[test]
    fn second_timestamp_requires_repair_and_drains_in_order() {
        let mut held=vec![Packet::default()];
        held[0].header.timestamp=1;
        assert_eq!(future_index(&held,2,false),None);
        assert_eq!(future_index(&held,2,true),Some(1));
        assert_eq!(future_index(&held,u32::MAX,true),Some(0));
        let mut earlier=Packet::default();
        earlier.header.timestamp=u32::MAX;
        held.insert(0,earlier);
        assert_eq!(future_index(&held,u32::MAX,true),Some(1));
        assert_eq!(future_index(&held,1,true),Some(2));
        assert_eq!(future_index(&held,2,true),None);
    }

    #[test]
    fn repair_only_for_current_hole_and_never_slide_deadline() {
        let mut frame=PendingVideoFrame::new(packet(0,true,&[0x7c,0x45,3]));
        let at=frame.first_packet_at+Duration::from_millis(16);
        frame.allow_repair(Some(65534),1,&[(1,at,false)],32,Some(21_000),500);
        assert_eq!(frame.repair,None);
        frame.allow_repair(Some(65534),1,&[(65535,at,false)],32,Some(21_000),500);
        assert_eq!(frame.repair,Some(Duration::from_millis(49)));
        frame.allow_repair(Some(65534),1,&[(65535,at,true)],32,Some(40_000),500);
        assert_eq!(frame.repair,Some(Duration::from_millis(49)));
        frame.insert(packet(65534,false,&[0x7c,0x85,1]));
        assert_eq!(frame.assemble(Some(65534),true),FrameAssembly::Pending);
        frame.insert(packet(65535,false,&[0x7c,5,2]));
        assert!(matches!(frame.assemble(Some(65534),true),FrameAssembly::Complete{..}));
    }

    #[test]
    fn repair_marker_first_wrap_and_duplicate() {
        let mut frame = PendingVideoFrame::new(packet(0, true, &[0x7c,0x45,3]));
        frame.insert(packet(65534, false, &[0x7c,0x85,1]));
        frame.insert(packet(65534, true, &[0x7c,0x85,9]));
        assert_eq!(frame.assemble(Some(65534), true), FrameAssembly::Pending);
        frame.insert(packet(65535, false, &[0x7c,5,2]));
        assert_eq!(frame.assemble(Some(65533), true), FrameAssembly::Pending);
        assert_eq!(frame.assemble(Some(65534), true), FrameAssembly::Complete {
            data: vec![0,0,0,1,0x65,1,2,3], marker_sequence: 0,
        });
    }

    #[test]
    fn malformed_stap_and_fragment_chains_are_rejected() {
        for payload in [&[24,0,4,1][..], &[24,0,1,7,0], &[24,0,0], &[0x7c,0x85,1],
                        &[0x7c,0xc5,1], &[0x61,1], &[25,1,1]] {
            let frame = PendingVideoFrame::new(packet(1,true,payload));
            assert_eq!(frame.assemble(None,true), FrameAssembly::Invalid);
        }
        let mut frame = PendingVideoFrame::new(packet(1,false,&[0x7c,0x85,1]));
        frame.insert(packet(2,true,&[0x7c,0x41,2]));
        assert_eq!(frame.assemble(None,true), FrameAssembly::Invalid);
    }

    #[test]
    fn access_unit_limit_includes_prefix() {
        for len in [MAX_AU-4, MAX_AU-3] {
            let frame = PendingVideoFrame::new(packet(1,true,&vec![1;len]));
            assert_eq!(matches!(frame.assemble(None,true),FrameAssembly::Complete{..}),len==MAX_AU-4);
        }
    }

    #[test]
    fn bytes_match_rtc_for_mixed_idr_and_inter_frames() {
        for count in [2, 8, 96, 256] {
            for kind in [1,5] {
                let mut payloads = vec![vec![9,0xf0],vec![24,0,3,0x67,1,2,0,2,0x68,3]];
                for i in 0..count {
                    let mut p = vec![0x7c,kind | if i==0 {128} else if i==count-1 {64} else {0}];
                    p.resize(1190,i as u8);
                    payloads.push(p);
                }
                payloads.push(vec![0x61,0x80,1]);
                let mut reference = H264Packet::default();
                let mut expected = Vec::new();
                let mut frame = PendingVideoFrame::new(packet(0,false,&payloads[0]));
                let marker_sequence = (payloads.len()-1) as u16;
                for (i,p) in payloads.iter().enumerate() {
                    let packet = packet(i as u16,i as u16==marker_sequence,p);
                    expected.extend_from_slice(&reference.depacketize(&packet.payload).unwrap());
                    if i!=0 { frame.insert(packet); }
                }
                for strict in [true,false] {
                    assert_eq!(frame.assemble(Some(0),strict),
                        FrameAssembly::Complete {data:expected.clone(),marker_sequence});
                }
            }
        }
    }
}
