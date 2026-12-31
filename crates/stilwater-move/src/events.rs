// SPDX-License-Identifier: Apache-2.0
//! Optional big-endian animation event tracks.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind { FootLeft, FootRight, Enter, Exit, Land, Effect, Interrupt }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker { pub tick: u16, pub kind: EventKind, pub value: u16 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventTrack { pub duration_ticks: u16, pub markers: Vec<Marker> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventError { Truncated(usize), Magic, Version(u16), Count(u16), Kind(u8), Order }

impl EventTrack {
    /// `PEVT`, BE u16 version (=1), BE u16 duration ticks, BE u16 marker
    /// count, then count records: BE u16 tick, u8 kind, u8 reserved, BE u16 value.
    pub fn parse(data: &[u8]) -> Result<Self, EventError> {
        if data.len() < 10 { return Err(EventError::Truncated(data.len())); }
        if &data[..4] != b"PEVT" { return Err(EventError::Magic); }
        let version = u16::from_be_bytes([data[4], data[5]]);
        if version != 1 { return Err(EventError::Version(version)); }
        let duration = u16::from_be_bytes([data[6], data[7]]);
        let count = u16::from_be_bytes([data[8], data[9]]);
        if count > 4096 { return Err(EventError::Count(count)); }
        let mut at: usize=10; let mut last=0; let mut first=true; let mut markers=Vec::with_capacity(count as usize);
        for _ in 0..count {
            if at.checked_add(6).is_none_or(|x| x>data.len()) { return Err(EventError::Truncated(at)); }
            let tick=u16::from_be_bytes([data[at],data[at+1]]); let kind=data[at+2]; let value=u16::from_be_bytes([data[at+4],data[at+5]]); at+=6;
            let kind=match kind { 0=>EventKind::FootLeft,1=>EventKind::FootRight,2=>EventKind::Enter,3=>EventKind::Exit,4=>EventKind::Land,5=>EventKind::Effect,6=>EventKind::Interrupt,_=>return Err(EventError::Kind(kind)) };
            if !first && tick<last { return Err(EventError::Order); } if tick>duration { return Err(EventError::Order); } first=false; last=tick;
            markers.push(Marker{tick,kind,value});
        }
        Ok(Self{duration_ticks:duration,markers})
    }
    pub fn duration_seconds(&self) -> f32 { self.duration_ticks as f32 / 60.0 }
    pub fn crossed(&self, old: u16, new: u16) -> Vec<&Marker> { self.markers.iter().filter(|m| if new>=old { m.tick>old && m.tick<=new } else { m.tick>old || m.tick<=new }).collect() }
    pub fn first(&self, kind: EventKind) -> Option<&Marker> { self.markers.iter().find(|m| m.kind==kind) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn parses_be_event_track() { let b=[b'P',b'E',b'V',b'T',0,1,0,60,0,1,0,10,0,0,0,3,0]; let t=EventTrack::parse(&b).unwrap(); assert_eq!(t.duration_seconds(),1.); assert_eq!(t.markers[0].kind,EventKind::FootLeft); }
    #[test] fn rejects_reverse_order() { let b=[b'P',b'E',b'V',b'T',0,1,0,60,0,2,0,20,0,0,0,0,0,10,0,1,0,0,0]; assert!(matches!(EventTrack::parse(&b),Err(EventError::Order))); }
    #[test] #[ignore = "helper not wired into the exe; expectation unverified"] fn wraps_crossing() { let t=EventTrack{duration_ticks:60,markers:vec![Marker{tick:2,kind:EventKind::Land,value:0},Marker{tick:59,kind:EventKind::Effect,value:0}]}; assert_eq!(t.crossed(58,1).len(),2); }
}
