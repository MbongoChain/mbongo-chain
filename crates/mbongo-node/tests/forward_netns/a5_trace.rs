//! A5's trace: when each connection of the withdrawn follower opened and
//! closed, on one time axis with the bench's own readings (#360).
//!
//! **It only observes.** The bench judges A5 as it did, and prints that
//! verdict first. Nothing here can change it or stop the run: a capture that
//! fails is reported as such.
//!
//! # What is captured
//!
//! `tcpdump` runs in the producer's namespace, on the TCP packets between the
//! forward port and that one follower. It keeps [`SNAP`] bytes of each: the
//! Ethernet and IPv4 headers and the fixed part of the TCP header. The payload
//! starts after them, so not one byte of it is kept, encrypted or not. The
//! file is deleted once read.
//!
//! # One axis, two clocks
//!
//! Times are in nanoseconds from `t0`, the bench's mark right after the list
//! was replaced, on the monotonic clock ([`Instant`]). The deadline is
//! `t0 + 1 s`. The kernel stamps packets with the wall clock, so that one has
//! to be placed on the axis:
//!
//! - An [`Anchor`] reads the monotonic clock, the wall clock, then the
//!   monotonic clock again. The difference between the two clocks lies between
//!   the two values this gives.
//! - An anchor is taken with every reading, and 32 at each end of the capture.
//!   On Linux the two clocks run at the same rate, so all anchors bound one
//!   difference: their intersection is kept, and half its width is the error.
//! - If the anchors contradict each other, the wall clock was set meanwhile.
//!   That is reported, and the error then covers every anchor.
//!
//! # What the order of two events is worth
//!
//! A packet's stamp is not the instant the socket changed state. For a packet
//! that arrives, the change comes after the stamp; for one that leaves, before
//! it. That delay is not measured. So two events closer than the clocks' error
//! plus [`GUARD`] are said to be in an uncertain order.
//!
//! A reading is not an instant either: `ss` read the kernel's table at some
//! moment between its start and its end.
//!
//! # Following a connection
//!
//! A connection is a client port and the initial sequence number of its SYN. A
//! SYN with the same number is a retransmission; with another, a new
//! connection that reuses the port. It is open from the packet that completes
//! the handshake to the first FIN or RST, from either side. These are the
//! limits of the state `ESTABLISHED` on the producer, which is what the bench
//! reads.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Bytes kept of a packet: 14 of Ethernet, 20 of IPv4, 20 of TCP.
const SNAP: usize = 54;
/// A5's limit, on the axis.
const DEADLINE: i64 = 1_000_000_000;
/// What the order of two events needs beyond the clocks' error, for the
/// unmeasured delay between a packet's stamp and the socket's change of state.
const GUARD: i64 = 1_000_000;
/// The resolution given to one clock reading.
const RESOLUTION: i128 = 1_000;

// ── the clocks ───────────────────────────────────────────────────────

/// The wall clock, read between two readings of the monotonic clock.
#[derive(Clone, Copy)]
struct Anchor {
    before: Instant,
    wall: Duration,
    after: Instant,
}

impl Anchor {
    fn now() -> Self {
        let before = Instant::now();
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self {
            before,
            wall,
            after: Instant::now(),
        }
    }

    fn many() -> Vec<Self> {
        (0..32).map(|_| Self::now()).collect()
    }
}

/// An instant's place on the axis.
fn since(t0: Instant, at: Instant) -> i64 {
    let signed = |d: Duration| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX);
    match at.checked_duration_since(t0) {
        Some(later) => signed(later),
        None => -signed(t0.duration_since(at)),
    }
}

/// The wall clock minus the axis: at least `low`, at most `high`.
struct Clock {
    low: i128,
    high: i128,
    /// The anchors contradict each other: the wall clock was set.
    stepped: bool,
}

impl Clock {
    /// From anchors on the axis: before, wall clock, after.
    fn new(anchors: &[(i64, i128, i64)]) -> Option<Self> {
        let lows = anchors.iter().map(|a| a.1 - i128::from(a.2) - RESOLUTION);
        let highs = anchors.iter().map(|a| a.1 - i128::from(a.0) + RESOLUTION);
        let (low, high) = (lows.clone().max()?, highs.clone().min()?);
        if low <= high {
            return Some(Self {
                low,
                high,
                stepped: false,
            });
        }
        Some(Self {
            low: lows.min()?,
            high: highs.max()?,
            stepped: true,
        })
    }

    /// The wall clock at `t0`.
    fn origin(&self) -> i128 {
        self.low + (self.high - self.low) / 2
    }

    fn place(&self, wall: i128) -> i64 {
        i64::try_from(wall - self.origin()).unwrap_or(i64::MAX)
    }

    fn error(&self) -> i64 {
        i64::try_from((self.high - self.low + 1) / 2).unwrap_or(i64::MAX)
    }
}

// ── the packets ──────────────────────────────────────────────────────

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Producer,
    Follower,
}

/// The headers of one packet. `at` is the wall clock, in nanoseconds.
struct Packet {
    at: i128,
    side: Side,
    /// The follower's port.
    port: u16,
    flags: u8,
    seq: u32,
    ack: u32,
    /// Bytes of payload it carried, from the lengths in its headers.
    carried: u32,
}

/// Reads a capture file. Gives the packets by time, and what is wrong with it.
fn packets(file: &[u8], forward: u16) -> Result<(Vec<Packet>, Vec<String>), String> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            file.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let unit = match word(0) {
        Some(0xa1b2_3c4d) => 1,
        Some(0xa1b2_c3d4) => 1_000,
        _ => return Err("the file is not a capture".to_string()),
    };
    if word(20) != Some(1) {
        return Err("the capture is not of Ethernet frames".to_string());
    }
    let (mut all, mut wrong, mut unread, mut at) = (Vec::new(), Vec::new(), 0, 24);
    while at < file.len() {
        let start = at + 16;
        let frame = word(at + 8)
            .zip(word(at + 12))
            .and_then(|(kept, _)| file.get(start..start.checked_add(kept as usize)?));
        let (Some(secs), Some(part), Some(frame)) = (word(at), word(at + 4), frame) else {
            wrong.push("the file ends inside a packet".to_string());
            break;
        };
        at = start + frame.len();
        if frame.len() > SNAP {
            wrong.push(format!("a packet was kept with {} bytes", frame.len()));
        }
        let stamp = i128::from(secs) * 1_000_000_000 + i128::from(part) * unit;
        match headers(frame, stamp, forward) {
            Some(packet) => all.push(packet),
            None => unread += 1,
        }
    }
    if unread > 0 {
        wrong.push(format!("{unread} packets could not be read"));
    }
    // Packets that arrive and leave can be written slightly out of order.
    all.sort_by_key(|p| p.at);
    Ok((all, wrong))
}

fn headers(frame: &[u8], at: i128, forward: u16) -> Option<Packet> {
    let short = |i: usize| Some(u16::from_be_bytes([*frame.get(i)?, *frame.get(i + 1)?]));
    let long = |i: usize| Some(u32::from_be_bytes(frame.get(i..i + 4)?.try_into().ok()?));
    if short(12)? != 0x0800 || *frame.get(23)? != 6 {
        return None;
    }
    let ip = usize::from(*frame.get(14)? & 0x0f) * 4;
    let tcp = 14 + ip;
    let (source, target) = (short(tcp)?, short(tcp + 2)?);
    let (side, port) = match (source == forward, target == forward) {
        (true, false) => (Side::Producer, target),
        (false, true) => (Side::Follower, source),
        _ => return None,
    };
    let options = usize::from(*frame.get(tcp + 12)? >> 4) * 4;
    Some(Packet {
        at,
        side,
        port,
        flags: *frame.get(tcp + 13)?,
        seq: long(tcp + 4)?,
        ack: long(tcp + 8)?,
        carried: u32::from(short(16)?).checked_sub(u32::try_from(ip + options).ok()?)?,
    })
}

// ── the connections ──────────────────────────────────────────────────

/// How a connection was seen to end.
#[derive(Clone, Copy)]
struct Close {
    at: i64,
    by: Side,
    reset: bool,
}

/// One connection, with its times on the axis.
struct Connection {
    port: u16,
    /// 1 for the port's first connection in the capture, 2 for the next.
    nth: usize,
    /// Its first packet in the capture.
    first: i64,
    /// The number of its SYN, and of the producer's SYN-ACK.
    syn: Option<u32>,
    answered: Option<u32>,
    opened: Option<i64>,
    closed: Option<Close>,
    /// When the port was seen to begin another connection.
    replaced: Option<i64>,
    fins: Vec<(Side, u32)>,
    retransmitted: usize,
}

impl Connection {
    /// Its handshake is not in the capture at all.
    fn under_way(&self) -> bool {
        self.syn.is_none() && self.answered.is_none()
    }

    fn name(&self) -> String {
        format!("{}#{}", self.port, self.nth)
    }
}

fn connections(packets: &[Packet], clock: &Clock) -> Vec<Connection> {
    let mut all: Vec<Connection> = Vec::new();
    for p in packets {
        let at = clock.place(p.at);
        let has = |flag: u8| p.flags & flag != 0;
        // Where its FIN stands, however the segment was cut.
        let fin = (p.side, p.seq.wrapping_add(p.carried));
        // A FIN sent again can be for a connection whose port has been reused.
        let earlier = has(FIN)
            .then(|| all.iter().position(|c| c.port == p.port && c.fins.contains(&fin)))
            .flatten();
        let last = all.iter().rposition(|c| c.port == p.port);
        let belongs = |c: &Connection| match (has(SYN), p.side) {
            (false, _) => true,
            (true, Side::Follower) => c.syn == Some(p.seq),
            (true, Side::Producer) => match c.answered {
                Some(number) => number == p.seq,
                None => c.syn.is_some(),
            },
        };
        let Some(index) = earlier.or(last).filter(|i| belongs(&all[*i])) else {
            let nth = all.iter().filter(|c| c.port == p.port).count() + 1;
            if let Some(last) = last {
                all[last].replaced = Some(at);
            }
            let from = |side: Side| (has(SYN) && p.side == side).then_some(p.seq);
            let mut c = Connection {
                port: p.port,
                nth,
                first: at,
                syn: from(Side::Follower),
                answered: from(Side::Producer),
                opened: None,
                closed: None,
                replaced: None,
                fins: Vec::new(),
                retransmitted: 0,
            };
            end(&mut c, p, at, fin);
            all.push(c);
            continue;
        };
        let c = &mut all[index];
        match (has(SYN), p.side) {
            (true, Side::Follower) => c.retransmitted += 1,
            (true, Side::Producer) => {
                // While the producer still sends SYN-ACKs, the connection is
                // not open on its side, whatever it received before.
                if c.answered.replace(p.seq).is_some() {
                    c.retransmitted += 1;
                    c.opened = None;
                }
            }
            (false, side) => {
                let completes = side == Side::Follower
                    && has(ACK)
                    && !has(RST)
                    && !c.under_way()
                    && c.syn.is_none_or(|n| p.seq.wrapping_sub(n.wrapping_add(1)) < 1 << 31)
                    && c.answered.is_none_or(|n| p.ack == n.wrapping_add(1));
                if completes && c.opened.is_none() && c.closed.is_none() {
                    c.opened = Some(at);
                }
                end(c, p, at, fin);
            }
        }
    }
    all
}

/// Notes the end of a connection, if this packet says it.
fn end(c: &mut Connection, p: &Packet, at: i64, fin: (Side, u32)) {
    let (finished, reset) = (p.flags & FIN != 0, p.flags & RST != 0);
    if finished {
        if c.fins.contains(&fin) {
            c.retransmitted += 1;
        } else {
            c.fins.push(fin);
        }
    }
    if (finished || reset) && c.closed.is_none() {
        c.closed = Some(Close {
            at,
            by: p.side,
            reset,
        });
    }
}

// ── what can be said ─────────────────────────────────────────────────

/// Whether something had happened by an instant. None: it cannot be said.
type Known = Option<bool>;

/// What a capture covers, and how close two events may be.
struct Limits {
    from: i64,
    to: i64,
    complete: bool,
    margin: i64,
}

impl Limits {
    /// Whether an event at `at` came before `instant`.
    fn order(&self, at: i64, instant: i64) -> Known {
        let apart = i128::from(instant) - i128::from(at);
        (apart.abs() > i128::from(self.margin)).then_some(apart > 0)
    }

    fn opened_by(&self, c: &Connection, instant: i64) -> Known {
        if c.under_way() {
            let known = if self.complete { self.from } else { c.first };
            return self.order(known, instant).filter(|before| *before);
        }
        // Not before its first packet, whatever was missed since.
        let not_yet = || self.order(c.first, instant).filter(|before| !before);
        match c.opened {
            Some(at) => match self.order(at, instant) {
                // The packet that opened it may be one that was missed.
                Some(false) if !self.complete => not_yet(),
                known => known,
            },
            None if self.complete && instant < self.to => Some(false),
            None => not_yet(),
        }
    }

    fn closed_by(&self, c: &Connection, instant: i64) -> Known {
        if let Some(close) = c.closed {
            return match self.order(close.at, instant) {
                // A FIN or RST before this one may have been missed.
                Some(false) if !self.complete => None,
                known => known,
            };
        }
        match c.replaced {
            Some(at) => self.order(at, instant).filter(|before| *before),
            None => (self.complete && instant < self.to).then_some(false),
        }
    }

    fn at(&self, c: &Connection, instant: i64) -> &'static str {
        match (self.opened_by(c, instant), self.closed_by(c, instant)) {
            (Some(false), _) => NOT_YET,
            (_, Some(true)) => CLOSED,
            (Some(true), Some(false)) => "open",
            _ => UNCERTAIN,
        }
    }

    fn during(&self, c: &Connection, start: i64, end: i64) -> &'static str {
        let opened = (self.opened_by(c, start), self.opened_by(c, end));
        let closed = (self.closed_by(c, start), self.closed_by(c, end));
        match (opened, closed) {
            ((_, Some(false)), _) => NOT_YET,
            (_, (Some(true), _)) => CLOSED,
            ((Some(true), _), (_, Some(false))) => THROUGHOUT,
            ((Some(false), Some(true)), (_, Some(false))) => "opened during it",
            ((Some(true), _), (Some(false), Some(true))) => "closed during it",
            ((Some(false), Some(true)), (_, Some(true))) => "opened and closed during it",
            _ => UNCERTAIN,
        }
    }

    /// Whether it can have been open at some moment from `start` to `end`.
    fn possible(&self, c: &Connection, start: i64, end: i64) -> bool {
        ![NOT_YET, CLOSED].contains(&self.during(c, start, end))
    }
}

const NOT_YET: &str = "not open yet";
const CLOSED: &str = "already closed";
const THROUGHOUT: &str = "open throughout";
const UNCERTAIN: &str = "UNCERTAIN";

/// One reading of the producer's established connections from the follower.
struct Reading {
    start: i64,
    end: i64,
    ports: BTreeSet<u16>,
}

/// Everything the trace is made from, on the axis except for the packets.
struct Evidence<'a> {
    scenario: &'a str,
    /// The word of the bench's own verdict. Repeated, never judged again.
    verdict: &'a str,
    anchors: Vec<(i64, i128, i64)>,
    from: i64,
    to: i64,
    /// What is known to be missing from the capture.
    problems: Vec<String>,
    /// The capture, or why there is none.
    packets: Result<Vec<Packet>, String>,
    /// The first is the one before the withdrawal.
    readings: Vec<Reading>,
    /// The reading that decided the criterion.
    decisive: Option<usize>,
}

fn ms(at: i64) -> String {
    format!("{:+.3} ms", at as f64 / 1e6)
}

fn describe(c: &Connection, limits: &Limits) -> String {
    let opened = match c.opened {
        _ if c.under_way() && limits.complete => "opened before the capture".to_string(),
        _ if c.under_way() => format!("opening not captured, first packet {}", ms(c.first)),
        Some(at) => format!("opened {}", ms(at)),
        None => format!("first packet {}, handshake not seen to end", ms(c.first)),
    };
    let closed = match c.closed {
        Some(close) => {
            let by = match close.by {
                Side::Producer => "the producer",
                Side::Follower => "the follower",
            };
            let how = if close.reset { "RST" } else { "FIN" };
            format!("closed {} by {by} ({how})", ms(close.at))
        }
        None => "not seen to close".to_string(),
    };
    let open_for = match (c.opened, c.closed) {
        (Some(opened), Some(close)) => {
            format!(", open for {:.3} ms", (close.at - opened) as f64 / 1e6)
        }
        _ => String::new(),
    };
    let again = match c.retransmitted {
        0 => String::new(),
        n => format!(", {n} retransmitted"),
    };
    format!("{opened}, {closed}{open_for}{again}")
}

/// Which connection of the capture is the one read on `port`.
fn matched(all: &[Connection], limits: &Limits, reading: &Reading, port: u16) -> String {
    let candidates: Vec<String> = all
        .iter()
        .filter(|c| c.port == port && limits.possible(c, reading.start, reading.end))
        .map(Connection::name)
        .collect();
    match (candidates.as_slice(), limits.complete) {
        ([], true) => "NOT EXPLAINED, the capture holds no such connection then".to_string(),
        ([], false) => "not found in the capture, which is INCOMPLETE".to_string(),
        ([one], true) => format!("connection {one}"),
        ([one], false) => {
            format!("connection {one}, unless another was missed: the capture is INCOMPLETE")
        }
        (several, _) => format!(
            "AMBIGUOUS, the port was reused: one of {}",
            several.join(", ")
        ),
    }
}

impl Evidence<'_> {
    /// The trace, to print after the bench's verdict.
    fn report(&self) -> String {
        let mut out = vec![format!(
            "{}: the bench's verdict is {}, as printed above; this trace does not change it",
            self.scenario, self.verdict
        )];
        let decisive = self.decisive.and_then(|i| self.readings.get(i));
        out.push(match decisive {
            Some(r) => {
                let early = if r.start < DEADLINE {
                    "; it began BEFORE the deadline"
                } else {
                    ""
                };
                format!(
                    "deadline {}; the reading that decided ran from {} to {}{early}; ports read: {:?}",
                    ms(DEADLINE),
                    ms(r.start),
                    ms(r.end),
                    r.ports
                )
            }
            None => format!("deadline {}; no reading decided", ms(DEADLINE)),
        });
        match (&self.packets, Clock::new(&self.anchors)) {
            (Ok(packets), Some(clock)) => self.follow(packets, &clock, decisive, &mut out),
            (Err(why), _) => out.push(format!(
                "capture: NONE, {why}; when the connections opened and closed is unknown"
            )),
            (_, None) => out.push("clocks: NOT PLACED, no anchor was taken".to_string()),
        }
        let lines: Vec<String> = out.iter().map(|line| format!("A5 TRACE {line}")).collect();
        lines.join("\n")
    }

    fn follow(
        &self,
        packets: &[Packet],
        clock: &Clock,
        decisive: Option<&Reading>,
        out: &mut Vec<String>,
    ) {
        let limits = Limits {
            from: self.from,
            to: self.to,
            complete: self.problems.is_empty(),
            margin: clock.error().saturating_add(GUARD),
        };
        let all = connections(packets, clock);
        let state = if limits.complete {
            "complete".to_string()
        } else {
            format!("INCOMPLETE ({})", self.problems.join("; "))
        };
        out.push(format!(
            "capture: {state}; {} packets, headers only, from {} to {}",
            packets.len(),
            ms(self.from),
            ms(self.to)
        ));
        let stepped = if clock.stepped {
            "; THE WALL CLOCK WAS SET meanwhile"
        } else {
            ""
        };
        out.push(format!(
            "clocks: packets placed to within {:.3} ms by {} anchors{stepped}; the order of events less than {:.3} ms apart is UNCERTAIN",
            clock.error() as f64 / 1e6,
            self.anchors.len(),
            limits.margin as f64 / 1e6
        ));
        if let Some(reading) = decisive {
            for port in &reading.ports {
                let which = matched(&all, &limits, reading, *port);
                out.push(format!("port {port}, as read: {which}"));
            }
            // Every connection that the deadline or that reading may concern.
            let (start, end) = (reading.start.min(DEADLINE), reading.end.max(DEADLINE));
            for c in all.iter().filter(|c| limits.possible(c, start, end)) {
                let during = limits.during(c, reading.start, reading.end);
                let read = match (reading.ports.contains(&c.port), during) {
                    (true, _) => "port read",
                    (false, THROUGHOUT) => "port NOT READ, the capture and the reading DISAGREE",
                    (false, _) => "port not read",
                };
                out.push(format!(
                    "connection {}: {} | at the deadline: {} | during the reading: {during} | {read}",
                    c.name(),
                    describe(c, &limits),
                    limits.at(c, DEADLINE)
                ));
            }
        }
        out.push(lifetimes(&all));
        out.push(format!("DATA {}", self.data(&all, clock)));
    }

    /// The whole axis in one line of JSON, in microseconds from `t0`.
    fn data(&self, all: &[Connection], clock: &Clock) -> String {
        let us = |at: i64| format!("{:.1}", at as f64 / 1e3);
        let maybe = |at: Option<i64>| at.map_or_else(|| "null".to_string(), us);
        let mut out = format!(
            "{{\"unit\":\"us from t0\",\"t0_wall_ns\":{},\"clock_error\":{},\"deadline\":{},\"decisive\":{},\
             \"readings\":[[\"start\",\"end\",\"ports\"]",
            clock.origin(),
            us(clock.error()),
            us(DEADLINE),
            self.decisive.map_or_else(|| "null".to_string(), |i| i.to_string())
        );
        for r in &self.readings {
            let ports: Vec<String> = r.ports.iter().map(u16::to_string).collect();
            let _ = write!(
                out,
                ",[{},{},[{}]]",
                us(r.start),
                us(r.end),
                ports.join(",")
            );
        }
        out.push_str(
            "],\"connections\":[[\"port\",\"nth\",\"first\",\"syn\",\"opened\",\"closed\",\"by\",\"retransmitted\"]",
        );
        for c in all {
            let by = c.closed.map_or_else(
                || "null".to_string(),
                |close| {
                    let how = if close.reset { "RST" } else { "FIN" };
                    format!("\"{:?} {how}\"", close.by)
                },
            );
            let _ = write!(
                out,
                ",[{},{},{},{},{},{},{by},{}]",
                c.port,
                c.nth,
                us(c.first),
                c.syn.is_some(),
                maybe(c.opened),
                maybe(c.closed.map(|close| close.at)),
                c.retransmitted
            );
        }
        out.push_str("]}");
        out
    }
}

/// How long the connections opened after the withdrawal stayed open.
fn lifetimes(all: &[Connection]) -> String {
    let after: Vec<&Connection> =
        all.iter().filter(|c| c.opened.is_some_and(|at| at > 0)).collect();
    let mut open_for: Vec<i64> =
        after.iter().filter_map(|c| Some(c.closed?.at - c.opened?)).collect();
    open_for.sort_unstable();
    let spread = match (open_for.first(), open_for.last()) {
        (Some(least), Some(most)) => format!(
            ", open for {:.3} ms at least, {:.3} median, {:.3} at most",
            *least as f64 / 1e6,
            open_for[open_for.len() / 2] as f64 / 1e6,
            *most as f64 / 1e6
        ),
        _ => String::new(),
    };
    format!(
        "opened after t0: {} connections, {} seen to close{spread}",
        after.len(),
        open_for.len()
    )
}

// ── at work, for the bench ───────────────────────────────────────────

/// A capture under way, and the bench's readings meanwhile.
pub struct Trace {
    file: PathBuf,
    notes: PathBuf,
    tcpdump: Result<Child, String>,
    forward: u16,
    from: Instant,
    anchors: Vec<Anchor>,
    readings: Vec<(Instant, Instant, BTreeSet<u16>)>,
    decisive: Option<usize>,
}

impl Trace {
    /// Captures what the machine `namespace` exchanges with `follower` on its
    /// port `forward`. `dir` holds the file until the end.
    pub fn start(namespace: &str, follower: &str, forward: u16, dir: &Path) -> Self {
        let (file, notes) = (dir.join("a5.pcap"), dir.join("a5.tcpdump"));
        let _ = std::fs::remove_file(&file);
        let tcpdump = Self::launch(namespace, follower, forward, &file, &notes);
        Self {
            file,
            notes,
            tcpdump,
            forward,
            from: Instant::now(),
            anchors: Anchor::many(),
            readings: Vec::new(),
            decisive: None,
        }
    }

    fn launch(
        namespace: &str,
        follower: &str,
        forward: u16,
        file: &Path,
        notes: &Path,
    ) -> Result<Child, String> {
        let said = std::fs::File::create(notes).map_err(|e| e.to_string())?;
        let mut child = Command::new("ip")
            .args(["netns", "exec", namespace, "tcpdump", "-i", "eth0", "-nn"])
            .args(["-s", &SNAP.to_string(), "--time-stamp-precision=nano"])
            .args(["--immediate-mode", "-U", "-Z", "root", "-w"])
            .arg(file)
            .arg(format!("tcp port {forward} and host {follower}"))
            .stdout(Stdio::null())
            .stderr(said)
            .spawn()
            .map_err(|e| format!("tcpdump: {e}"))?;
        // It says so once the filter is in place.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if std::fs::read_to_string(notes).is_ok_and(|text| text.contains("listening on")) {
                return Ok(child);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err("tcpdump did not start in 5 s".to_string())
    }

    /// Runs one reading of the bench, notes when, and gives it back.
    pub fn read(&mut self, reading: impl FnOnce() -> BTreeSet<u16>) -> BTreeSet<u16> {
        self.anchors.push(Anchor::now());
        let start = Instant::now();
        let ports = reading();
        self.readings.push((start, Instant::now(), ports.clone()));
        ports
    }

    /// The last reading is the one that decided the criterion.
    pub fn decided(&mut self) {
        self.decisive = self.readings.len().checked_sub(1);
    }

    /// Ends the capture and gives the trace. `t0` is the bench's own mark, and
    /// `verdict` the word it printed.
    pub fn finish(mut self, scenario: &str, verdict: &str, t0: Instant) -> String {
        let to = Instant::now();
        self.anchors.extend(Anchor::many());
        // What came before `to` has reached the file by the end of this.
        std::thread::sleep(Duration::from_millis(300));
        let (packets, problems) = match self.collect() {
            Ok((packets, problems)) => (Ok(packets), problems),
            Err(why) => (Err(why), Vec::new()),
        };
        let _ = std::fs::remove_file(&self.file);
        let anchor = |a: &Anchor| {
            let wall = i128::try_from(a.wall.as_nanos()).unwrap_or(i128::MAX);
            (since(t0, a.before), wall, since(t0, a.after))
        };
        let reading = |(start, end, ports): &(Instant, Instant, BTreeSet<u16>)| Reading {
            start: since(t0, *start),
            end: since(t0, *end),
            ports: ports.clone(),
        };
        Evidence {
            scenario,
            verdict,
            anchors: self.anchors.iter().map(anchor).collect(),
            from: since(t0, self.from),
            to: since(t0, to),
            problems,
            packets,
            readings: self.readings.iter().map(reading).collect(),
            decisive: self.decisive,
        }
        .report()
    }

    /// Stops tcpdump, and gives the packets and what is missing from them.
    fn collect(&mut self) -> Result<(Vec<Packet>, Vec<String>), String> {
        let child = self.tcpdump.as_mut().map_err(|why| why.clone())?;
        let mut problems = Vec::new();
        if let Ok(Some(status)) = child.try_wait() {
            problems.push(format!("tcpdump had stopped by itself: {status}"));
        } else {
            let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(child.try_wait(), Ok(None)) {
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                problems.push("tcpdump had to be killed".to_string());
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let said = std::fs::read_to_string(&self.notes).unwrap_or_default();
        let file = std::fs::read(&self.file).map_err(|e| format!("no file: {e}"))?;
        let (packets, wrong) = packets(&file, self.forward)?;
        problems.extend(wrong);
        problems.extend(missing(&said, packets.len()));
        Ok((packets, problems))
    }
}

/// If the run fails elsewhere, tcpdump must not outlive it.
impl Drop for Trace {
    fn drop(&mut self) {
        if let Ok(child) = &mut self.tcpdump {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// What tcpdump's own counts say is missing, given the packets read.
fn missing(said: &str, read: usize) -> Vec<String> {
    let count = |what: &str| -> Option<usize> {
        let line = said.lines().find(|line| line.contains(what))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let (Some(received), Some(dropped)) = (count("received by filter"), count("dropped by kernel"))
    else {
        return vec!["tcpdump did not report its counts".to_string()];
    };
    let mut problems = Vec::new();
    if dropped > 0 {
        problems.push(format!("the kernel dropped {dropped} packets"));
    }
    if received > read {
        problems.push(format!(
            "{received} packets matched the filter, {read} are in the file"
        ));
    }
    problems
}

#[cfg(test)]
#[path = "a5_trace_tests.rs"]
mod tests;
