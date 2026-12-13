//! TSL UMD tally input (versions 3.1 and 5.0), used by Fader Start.
//!
//! Only the tally lamps are read, the text is ignored. 3.1 is a packet of 18 bytes (address byte
//! `0x80 + 0..=126`, control byte, 16 characters). 5.0 is a packet with a 16-bit length, version,
//! flags and screen, followed by one message per display (index, control, text); all 16-bit values
//! are little-endian. Over UDP one datagram holds one packet. Over TCP, 3.1 packets follow each other
//! and 5.0 packets are framed with `0xFE 0x02` and a doubled `0xFE` inside.

/// Lamp colours of one display: `0` off, `1` red, `2` green, `3` amber, `4` «on» (3.1 has no colour).
pub type Lamps = [u8; 4];

/// The state of one display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Display {
    /// 5.0 screen; `None` for 3.1.
    pub screen: Option<u16>,
    /// 3.1 address or 5.0 display index (`0xFFFF`: all displays of the screen).
    pub index: u16,
    /// 3.1: tally 1 to 4. 5.0: right hand, left hand, text, unused.
    pub lamps: Lamps,
}

/// Which lamp colours count as «open».
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colour {
    #[default]
    Any,
    Red,
    Green,
    Amber,
}

impl Display {
    /// Is the lamp lit, for the display addressed by `screen` and `index`?
    /// `None`: this message is for another display. `lamp` is 0 (any lamp) or 1 to 4.
    pub fn open_for(&self, screen: u16, index: u16, lamp: u8, colour: Colour) -> Option<bool> {
        if self.index != index && self.index != 0xFFFF {
            return None;
        }
        if self.screen.is_some_and(|s| s != screen && s != 0xFFFF) {
            return None;
        }
        let lit = |c: u8| {
            c == 4
                || match colour {
                    Colour::Any => c > 0,
                    Colour::Red => c == 1,
                    Colour::Green => c == 2,
                    Colour::Amber => c == 3,
                }
        };
        Some(match lamp {
            1..=4 => lit(self.lamps[lamp as usize - 1]),
            _ => self.lamps.iter().any(|c| lit(*c)),
        })
    }
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

/// The displays of one packet (3.1 or 5.0); a packet that does not fit gives nothing.
pub fn parse_packet(b: &[u8]) -> Vec<Display> {
    if b.len() >= 18 && b[0] & 0x80 != 0 && b.len() != le16(b, 0).unwrap_or(0) as usize + 2 {
        // 3.1 (4.0 adds bytes at the end, they are ignored)
        let c = b[1];
        let on = |bit: u8| if c & (1 << bit) != 0 { 4 } else { 0 };
        return vec![Display {
            screen: None,
            index: u16::from(b[0] & 0x7F),
            lamps: [on(0), on(1), on(2), on(3)],
        }];
    }
    parse_v5(b).unwrap_or_default()
}

fn parse_v5(b: &[u8]) -> Option<Vec<Display>> {
    let pbc = le16(b, 0)? as usize;
    if b.len() < pbc + 2 || pbc < 4 {
        return None;
    }
    let b = &b[..pbc + 2];
    let flags = *b.get(3)?;
    if flags & 0x02 != 0 {
        return Some(Vec::new()); // a control message, not display data
    }
    let screen = le16(b, 4)?;
    let mut at = 6;
    let mut out = Vec::new();
    while at < b.len() {
        let index = le16(b, at)?;
        let control = le16(b, at + 2)?;
        if control & 0x8000 != 0 {
            break; // control data: not defined in 5.0, nothing more to read
        }
        let len = le16(b, at + 4)? as usize;
        at += 6 + len;
        if at > b.len() {
            break;
        }
        let c = |shift: u16| ((control >> shift) & 3) as u8;
        out.push(Display {
            screen: Some(screen),
            index,
            lamps: [c(0), c(4), c(2), 0],
        });
    }
    Some(out)
}

/// Cuts the packets out of a TCP byte stream.
#[derive(Debug, Default)]
pub struct StreamDecoder {
    buf: Vec<u8>,
}

impl StreamDecoder {
    pub fn feed(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        if self.buf.len() > 8192 {
            self.buf.clear();
            return Vec::new();
        }
        let mut out = Vec::new();
        loop {
            match self.buf.first().copied() {
                None => break,
                Some(0xFE) => {
                    if self.buf.len() < 2 {
                        break;
                    }
                    if self.buf[1] != 0x02 {
                        self.buf.remove(0);
                        continue;
                    }
                    // unstuff until the length of the packet is reached
                    let mut raw = Vec::new();
                    let mut i = 2;
                    let mut need = None;
                    let mut cut = false;
                    while i < self.buf.len() {
                        if self.buf[i] == 0xFE {
                            if i + 1 >= self.buf.len() {
                                break; // wait for the second byte
                            }
                            i += 1;
                        }
                        raw.push(self.buf[i]);
                        i += 1;
                        if need.is_none() && raw.len() == 2 {
                            need = Some(u16::from_le_bytes([raw[0], raw[1]]) as usize + 2);
                        }
                        if need == Some(raw.len()) {
                            cut = true;
                            break;
                        }
                    }
                    if !cut {
                        break;
                    }
                    self.buf.drain(..i);
                    out.push(raw);
                }
                Some(b) if b & 0x80 != 0 => {
                    if self.buf.len() < 18 {
                        break;
                    }
                    out.push(self.buf.drain(..18).collect());
                }
                Some(_) => {
                    self.buf.remove(0);
                }
            }
        }
        out
    }
}

/// Builds a 3.1 packet (tests and tools).
pub fn build_v31(address: u8, tallies: [bool; 4], text: &str) -> Vec<u8> {
    let mut p = vec![0x80 + (address & 0x7F), 0x30];
    for (i, t) in tallies.iter().enumerate() {
        if *t {
            p[1] |= 1 << i;
        }
    }
    let mut t: Vec<u8> = text.bytes().take(16).collect();
    t.resize(16, b' ');
    p.extend(t);
    p
}

/// Builds a 5.0 packet with the displays `(index, right hand, text, left hand colour)`.
pub fn build_v50(screen: u16, displays: &[(u16, u8, u8, u8)]) -> Vec<u8> {
    let mut body = vec![0u8, 0];
    body.extend(screen.to_le_bytes());
    for (index, rh, txt, lh) in displays {
        body.extend(index.to_le_bytes());
        let control = u16::from(*rh & 3) | u16::from(*txt & 3) << 2 | u16::from(*lh & 3) << 4;
        body.extend((control | 3 << 6).to_le_bytes());
        body.extend(0u16.to_le_bytes());
    }
    let mut p = (body.len() as u16).to_le_bytes().to_vec();
    p.extend(body);
    p
}

/// Frames a 5.0 packet for TCP.
pub fn frame_v50(packet: &[u8]) -> Vec<u8> {
    let mut o = vec![0xFE, 0x02];
    for b in packet {
        o.push(*b);
        if *b == 0xFE {
            o.push(0xFE);
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_31_packet_gives_the_tally_lamps_of_its_address() {
        let p = build_v31(5, [false, true, false, false], "FADER 5");
        assert_eq!(p.len(), 18);
        let d = parse_packet(&p);
        assert_eq!(d.len(), 1);
        assert_eq!(
            (d[0].index, d[0].screen, d[0].lamps),
            (5, None, [0, 4, 0, 0])
        );
        assert_eq!(d[0].open_for(0, 5, 0, Colour::Any), Some(true));
        assert_eq!(
            d[0].open_for(0, 5, 2, Colour::Red),
            Some(true),
            "3.1 has no colours"
        );
        assert_eq!(d[0].open_for(0, 5, 1, Colour::Any), Some(false));
        assert_eq!(d[0].open_for(0, 6, 0, Colour::Any), None);
        assert!(parse_packet(&p[..17]).is_empty());
    }

    #[test]
    fn a_50_packet_gives_the_displays_with_their_colours() {
        let p = build_v50(2, &[(3, 1, 0, 0), (4, 0, 2, 3)]);
        let d = parse_packet(&p);
        assert_eq!(d.len(), 2);
        assert_eq!(
            (d[0].screen, d[0].index, d[0].lamps),
            (Some(2), 3, [1, 0, 0, 0])
        );
        assert_eq!(d[1].lamps, [0, 3, 2, 0]);
        assert_eq!(d[0].open_for(2, 3, 0, Colour::Red), Some(true));
        assert_eq!(d[0].open_for(2, 3, 0, Colour::Green), Some(false));
        assert_eq!(d[0].open_for(2, 3, 1, Colour::Any), Some(true));
        assert_eq!(d[0].open_for(2, 3, 2, Colour::Any), Some(false));
        assert_eq!(d[0].open_for(1, 3, 0, Colour::Any), None, "other screen");
        assert_eq!(d[0].open_for(2, 4, 0, Colour::Any), None, "other display");
        assert_eq!(d[1].open_for(2, 4, 2, Colour::Amber), Some(true));
        // a packet that is cut off gives nothing
        assert!(parse_packet(&p[..p.len() - 3]).is_empty());
    }

    #[test]
    fn broadcast_index_and_screen_apply_to_every_display() {
        let d = parse_packet(&build_v50(0xFFFF, &[(0xFFFF, 0, 2, 0)]));
        assert_eq!(d[0].open_for(7, 12, 0, Colour::Any), Some(true));
        assert_eq!(d[0].open_for(7, 12, 1, Colour::Any), Some(false));
    }

    #[test]
    fn the_tcp_stream_is_cut_into_packets() {
        let mut dec = StreamDecoder::default();
        let a = build_v31(1, [true; 4], "A");
        let b = build_v31(2, [false; 4], "B");
        let mut stream = a.clone();
        stream.extend(&b);
        // arrives in odd pieces, with a stray byte in front
        let mut got = dec.feed(&[0x11]);
        for piece in stream.chunks(7) {
            got.extend(dec.feed(piece));
        }
        assert_eq!(got, [a, b]);
        // 5.0 framed; the length 0xFE in the packet is doubled on the wire
        let p = build_v50(0xFE, &[(0xFE, 1, 0, 0)]);
        let framed = frame_v50(&p);
        assert!(framed.len() > p.len() + 2);
        let mut got = Vec::new();
        for piece in framed.chunks(3) {
            got.extend(dec.feed(piece));
        }
        assert_eq!(got, std::slice::from_ref(&p));
        assert_eq!(parse_packet(&got[0])[0].index, 0xFE);
        // two framed packets in one piece
        let mut two = frame_v50(&p);
        two.extend(frame_v50(&p));
        assert_eq!(dec.feed(&two).len(), 2);
    }
}
