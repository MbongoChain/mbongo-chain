//! The trace on captures written by hand, whose right answer is known. Every
//! case goes through the file format, as a real capture does.

use super::*;

const PORT: u16 = 9955;
const CLIENT: u16 = 38474;
/// The wall clock at `t0`.
const WALL: i128 = 1_800_000_000_000_000_000;
/// One millisecond of the axis.
const MS: i64 = 1_000_000;

/// A capture file under construction, with nanosecond stamps.
struct File(Vec<u8>);

impl File {
    fn new() -> Self {
        let words = [0xa1b2_3c4d_u32, 0x0004_0002, 0, 0, 54, 1];
        Self(words.iter().flat_map(|w| w.to_le_bytes()).collect())
    }

    /// One packet at `at` on the axis: the 54 bytes that are kept of it.
    fn packet(&mut self, at: i64, side: Side, port: u16, flags: u8, numbers: [u32; 3]) {
        let [seq, ack, carried] = numbers;
        let stamp = WALL + i128::from(at);
        let length = 40 + carried;
        let words = [
            u32::try_from(stamp / 1_000_000_000).unwrap(),
            u32::try_from(stamp % 1_000_000_000).unwrap(),
            54,
            14 + length,
        ];
        self.0.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        let mut frame = [0u8; 54];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        frame[14] = 0x45;
        frame[16..18].copy_from_slice(&u16::try_from(length).unwrap().to_be_bytes());
        frame[23] = 6;
        let (source, target) = match side {
            Side::Producer => (PORT, port),
            Side::Follower => (port, PORT),
        };
        frame[34..36].copy_from_slice(&source.to_be_bytes());
        frame[36..38].copy_from_slice(&target.to_be_bytes());
        frame[38..42].copy_from_slice(&seq.to_be_bytes());
        frame[42..46].copy_from_slice(&ack.to_be_bytes());
        frame[46] = 5 << 4;
        frame[47] = flags;
        self.0.extend(frame);
    }

    /// A handshake that ends at `at`. The numbers start at `isn`.
    fn open(&mut self, at: i64, port: u16, isn: u32) {
        self.packet(at - 60_000, Side::Follower, port, SYN, [isn, 0, 0]);
        self.packet(
            at - 40_000,
            Side::Producer,
            port,
            SYN | ACK,
            [isn + 500, isn + 1, 0],
        );
        self.packet(at, Side::Follower, port, ACK, [isn + 1, isn + 501, 0]);
    }

    /// The producer ends it at `at`, and the follower a little later.
    fn close(&mut self, at: i64, port: u16, isn: u32) {
        let (mine, yours) = (isn + 501, isn + 1);
        self.packet(at, Side::Producer, port, FIN | ACK, [mine, yours, 90]);
        self.packet(
            at + 50_000,
            Side::Follower,
            port,
            FIN | ACK,
            [yours, mine + 91, 0],
        );
    }
}

fn reading(start: i64, end: i64, ports: &[u16]) -> Reading {
    Reading {
        start,
        end,
        ports: ports.iter().copied().collect(),
    }
}

/// The evidence of a run whose decisive reading is `decisive`.
fn evidence(file: &File, decisive: Reading) -> Evidence<'static> {
    let (packets, problems) = match packets(&file.0, PORT) {
        Ok((packets, wrong)) => (Ok(packets), wrong),
        Err(why) => (Err(why), Vec::new()),
    };
    Evidence {
        scenario: "with the other followers busy",
        verdict: "FAIL",
        anchors: vec![(0, WALL, 0), (3_000 * MS, WALL + 3_000_000_000, 3_000 * MS)],
        from: -8_000 * MS,
        to: 12_000 * MS,
        problems,
        packets,
        readings: vec![reading(-40 * MS, -10 * MS, &[47352]), decisive],
        decisive: Some(1),
    }
}

/// The report's lines that start with `what`.
fn lines(report: &str, what: &str) -> Vec<String> {
    let start = format!("A5 TRACE {what}");
    report.lines().filter(|l| l.starts_with(&start)).map(str::to_string).collect()
}

/// The one line about connection `name`, which has to say every one of `parts`.
fn says(report: &str, name: &str, parts: &[&str]) {
    let found = lines(report, &format!("connection {name}:"));
    assert_eq!(found.len(), 1, "{name} in:\n{report}");
    for part in parts {
        assert!(found[0].contains(part), "{part:?} is not in {:?}", found[0]);
    }
}

// ── the three cases asked for in #360 ────────────────────────────────

#[test]
fn a5_trace_a_connection_that_spans_the_deadline() {
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    file.close(1_050 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    says(
        &report,
        "38474#1",
        &[
            "SYN +979.940 ms, handshake ended +980.000 ms, first FIN +1050.000 ms by the producer, \
             SYN to first FIN 70.060 ms, last packet +1050.050 ms by the follower |",
            "| out of ESTABLISHED by +1050.000 ms, from a packet of the producer |",
            // The reading listed it after the deadline: that is what shows it.
            "| producer's socket at the deadline: ESTABLISHED |",
            "| during the reading: ESTABLISHED at some moment of it |",
            "| port read",
        ],
    );
    assert_eq!(
        lines(&report, "port "),
        ["A5 TRACE port 38474, as read: connection 38474#1"]
    );

    // The same packets and an empty reading: the socket can have left
    // ESTABLISHED well before the FIN was sent.
    let empty = evidence(&file, reading(1_035 * MS, 1_045 * MS, &[])).report();
    says(
        &empty,
        "38474#1",
        &[
            "deadline: UNCERTAIN |",
            "reading: UNCERTAIN |",
            "NOT EXPLAINED: no FIN or RST before the reading ended",
        ],
    );

    // A later reading listed it too: it was there all along.
    let mut run = evidence(&file, reading(1_010 * MS, 1_020 * MS, &[CLIENT]));
    run.readings.push(reading(1_030 * MS, 1_040 * MS, &[CLIENT]));
    says(
        &run.report(),
        "38474#1",
        &["reading: ESTABLISHED throughout |"],
    );
    // Then the decisive one should have listed it.
    run.readings[1].ports.clear();
    says(
        &run.report(),
        "38474#1",
        &["NOT READ, the readings and the capture DISAGREE"],
    );
}

/// Also the example of the output: the whole of it, word for word.
#[test]
fn a5_trace_a_connection_that_begins_during_the_reading() {
    let mut file = File::new();
    file.open(900 * MS, 38_470, 5_000);
    file.close(904 * MS, 38_470, 5_000);
    file.open(1_050 * MS, CLIENT, 7_000);
    file.close(1_054 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    assert_eq!(
        report,
        r#"A5 TRACE with the other followers busy: the bench's verdict is FAIL, as printed above; this trace does not change it
A5 TRACE deadline +1000.000 ms; the reading that decided ran from +1035.000 ms to +1067.000 ms; ports read: {38474}
A5 TRACE capture: complete; 10 packets, headers only, from -8000.000 ms to +12000.000 ms
A5 TRACE clocks: packets placed to within 0.001 ms by 2 anchors; the order of events less than 1.001 ms apart is UNCERTAIN
A5 TRACE at the deadline, sockets that can have been ESTABLISHED: none
A5 TRACE during the reading: 5 packets seen, on ports {38474}; ports read: {38474}
A5 TRACE port 38474, as read: connection 38474#1
A5 TRACE connection 38474#1: SYN +1049.940 ms, handshake ended +1050.000 ms, first FIN +1054.000 ms by the producer, SYN to first FIN 4.060 ms, last packet +1054.050 ms by the follower | out of ESTABLISHED by +1054.000 ms, from a packet of the producer | producer's socket at the deadline: not ESTABLISHED yet | during the reading: ESTABLISHED at some moment of it | port read
A5 TRACE SYN after t0: 2 connections, 2 with a first FIN, 0 with a RST and no FIN before it; SYN to first FIN: 4.060 ms at least, 4.060 median, 4.060 at most
A5 TRACE DATA {"unit":"us from t0","t0_wall_ns":1800000000000000000,"clock_error":1.0,"deadline":1000000.0,"decisive":1,"capture":{"from":-8000000.0,"to":12000000.0,"problems":[]},"readings":[["start","end","ports"],[-40000.0,-10000.0,[47352]],[1035000.0,1067000.0,[38474]]],"connections":[["port","nth","first","syn","handshake","first_end","by","left_established_by","retransmitted"],[38470,1,899940.0,true,900000.0,904000.0,"Producer FIN",904000.0,0],[38474,1,1049940.0,true,1050000.0,1054000.0,"Producer FIN",1054000.0,0]],"packets":[["port","nth","at","by","flags","seq","ack","carried"],[38474,1,1049940.0,"Follower",2,7000,0,0],[38474,1,1049960.0,"Producer",18,7500,7001,0],[38474,1,1050000.0,"Follower",16,7001,7501,0],[38474,1,1054000.0,"Producer",17,7501,7001,90],[38474,1,1054050.0,"Follower",17,7001,7592,0]]}"#
    );

    // The same, but it outlives the reading.
    let mut file = File::new();
    file.open(1_050 * MS, CLIENT, 7_000);
    file.close(1_090 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    says(
        &report,
        "38474#1",
        &[
            "deadline: not ESTABLISHED yet |",
            "reading: ESTABLISHED at some moment of it |",
        ],
    );
}

#[test]
fn a5_trace_an_incomplete_capture_claims_only_what_it_holds() {
    // The kernel dropped packets, and the end of the connection is one that
    // may be among them. What was seen before the deadline still stands.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    let mut run = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
    run.problems.push("the kernel dropped 3 packets".to_string());
    let report = run.report();
    assert_eq!(
        lines(&report, "capture:"),
        ["A5 TRACE capture: INCOMPLETE (the kernel dropped 3 packets); 3 packets, headers only, \
          from -8000.000 ms to +12000.000 ms"]
    );
    says(
        &report,
        "38474#1",
        &[
            "handshake ended +980.000 ms, no FIN or RST seen",
            "deadline: UNCERTAIN |",
            "reading: UNCERTAIN |",
        ],
    );
    assert!(lines(&report, "port ")[0].contains("unless another was missed"));

    // The same file from a capture that missed nothing: it never closed.
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    says(
        &report,
        "38474#1",
        &[
            "| never shown out of ESTABLISHED |",
            "deadline: ESTABLISHED |",
            "reading: ESTABLISHED at some moment of it |",
        ],
    );

    // Its SYN came after the deadline: that holds, whatever was missed.
    let mut file = File::new();
    file.open(1_050 * MS, CLIENT, 7_000);
    let mut run = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
    run.problems.push("the kernel dropped 3 packets".to_string());
    says(
        &run.report(),
        "38474#1",
        &["deadline: not ESTABLISHED yet |"],
    );
}

/// The first packet seen to open or close a connection may follow one that was
/// missed: on the late side of it, an incomplete capture says nothing.
#[test]
fn a5_trace_an_incomplete_capture_does_not_date_an_event_by_what_it_saw_first() {
    let deadline = |file: &File, complete: bool| {
        let mut run = evidence(file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
        if !complete {
            run.problems.push("the kernel dropped 3 packets".to_string());
        }
        let line = lines(&run.report(), "connection 38474#1").remove(0);
        line.split(" | ").nth(2).unwrap().replace("producer's socket ", "")
    };
    // The handshake may have ended before the first answer that was kept.
    let mut file = File::new();
    let (follower, producer) = (Side::Follower, Side::Producer);
    file.packet(980 * MS, follower, CLIENT, SYN, [7_000, 0, 0]);
    file.packet(981 * MS, producer, CLIENT, SYN | ACK, [9_000, 7_001, 0]);
    file.packet(1_040 * MS, follower, CLIENT, ACK, [7_301, 9_001, 0]);
    assert_eq!(
        deadline(&file, true),
        "at the deadline: not ESTABLISHED yet"
    );
    assert_eq!(deadline(&file, false), "at the deadline: UNCERTAIN");

    // A second connection may be the one that was read.
    let mut file = File::new();
    file.open(900 * MS, CLIENT, 7_000);
    file.close(1_040 * MS, CLIENT, 7_000);
    assert_eq!(deadline(&file, true), "at the deadline: ESTABLISHED");
    assert_eq!(deadline(&file, false), "at the deadline: UNCERTAIN");
}

#[test]
fn a5_trace_a_capture_that_misses_the_connection_or_ends_early() {
    // The port that was read is not in the capture.
    let file = File::new();
    let mut run = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
    let port = |run: &Evidence| lines(&run.report(), "port ").join("\n");
    assert!(port(&run).contains("NOT EXPLAINED"));
    run.problems.push("the kernel dropped 3 packets".to_string());
    assert!(port(&run).contains("not found in the capture, which is INCOMPLETE"));

    // It stopped before the reading, which listed the port all the same.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    let mut run = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
    run.to = 1_010 * MS;
    run.problems.push("tcpdump had stopped by itself".to_string());
    says(
        &run.report(),
        "38474#1",
        &["deadline: UNCERTAIN |", "reading: UNCERTAIN |"],
    );

    // Cut inside its last packet.
    file.0.truncate(file.0.len() - 5);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    assert!(lines(&report, "capture:")[0]
        .contains("INCOMPLETE (the file ends inside a packet); 2 packets"));

    // Not a capture at all, or none.
    for (text, why) in [
        (&b""[..], "not a capture"),
        (b"0123456789012345678901234", "not a capture"),
    ] {
        let file = File(text.to_vec());
        let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
        assert!(lines(&report, "capture: NONE,")[0].contains(why));
        assert_eq!(lines(&report, "connection ").len(), 0);
    }
}

// ── what a first FIN shows, and what it does not ─────────────────────

/// The end of a line about a connection: the two states and the port.
fn states(report: &str, name: &str) -> String {
    let line = lines(report, &format!("connection {name}:")).remove(0);
    let at = line.find("producer's socket at").unwrap();
    line[at..].to_string()
}

#[test]
fn a5_trace_a_first_fin_before_the_deadline_with_traffic_the_other_way_after_it() {
    let (follower, producer) = (Side::Follower, Side::Producer);
    let empty = || reading(1_035 * MS, 1_041 * MS, &[]);

    // The producer ends its side; the follower goes on, and ends 30 ms later.
    // The connection is not over at the deadline, but the producer's socket
    // has left ESTABLISHED: it sends a FIN only then.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    file.packet(990 * MS, producer, CLIENT, FIN | ACK, [7_501, 7_001, 0]);
    file.packet(1_010 * MS, follower, CLIENT, ACK, [7_001, 7_502, 400]);
    file.packet(1_020 * MS, follower, CLIENT, FIN | ACK, [7_401, 7_502, 0]);
    let report = evidence(&file, empty()).report();
    says(
        &report,
        "38474#1",
        &[
            "first FIN +990.000 ms by the producer",
            "last packet +1020.000 ms by the follower",
        ],
    );
    assert_eq!(
        states(&report, "38474#1"),
        "producer's socket at the deadline: no longer ESTABLISHED | \
         during the reading: no longer ESTABLISHED | port not read"
    );
    assert!(!report.contains("closed"), "{report}");

    // The follower ends its side; the producer still sends, and only
    // acknowledges that FIN after the deadline. Until it does, nothing
    // shows that it has taken the FIN into account.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    file.packet(990 * MS, follower, CLIENT, FIN | ACK, [7_001, 7_501, 0]);
    file.packet(995 * MS, producer, CLIENT, ACK, [7_501, 7_001, 90]);
    file.packet(1_010 * MS, producer, CLIENT, ACK, [7_591, 7_002, 90]);
    let report = evidence(&file, empty()).report();
    says(
        &report,
        "38474#1",
        &["first FIN +990.000 ms by the follower"],
    );
    assert_eq!(
        states(&report, "38474#1"),
        "producer's socket at the deadline: UNCERTAIN | \
         during the reading: no longer ESTABLISHED | port not read"
    );

    // Acknowledged before the deadline: it had left by then.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    file.packet(990 * MS, follower, CLIENT, FIN | ACK, [7_001, 7_501, 0]);
    file.packet(991 * MS, producer, CLIENT, ACK, [7_501, 7_002, 0]);
    file.packet(1_010 * MS, producer, CLIENT, ACK, [7_501, 7_002, 90]);
    let report = evidence(&file, empty()).report();
    assert!(states(&report, "38474#1").contains("deadline: no longer ESTABLISHED |"));

    // The follower's RST, that nothing answers, shows no more than its FIN.
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    file.packet(990 * MS, follower, CLIENT, RST, [7_001, 0, 0]);
    let report = evidence(&file, empty()).report();
    says(
        &report,
        "38474#1",
        &["RST +990.000 ms by the follower, no FIN before it"],
    );
    assert!(states(&report, "38474#1").contains("deadline: UNCERTAIN |"));
    assert!(states(&report, "38474#1").contains("reading: UNCERTAIN |"));
}

/// Run 3 at 0 sources of the first CI of this trace: SYN, handshake, the
/// producer's FIN less than 1 ms before the deadline, then an empty reading.
#[test]
fn a5_trace_a_first_fin_within_the_margin_of_the_deadline() {
    let trace = |fin: i64| {
        let mut file = File::new();
        file.open(998_220_700, 56_672, 7_000);
        file.packet(fin, Side::Producer, 56_672, FIN | ACK, [7_501, 7_001, 90]);
        evidence(&file, reading(1_033_309_300, 1_041_257_100, &[])).report()
    };
    let report = trace(999_008_100);
    says(
        &report,
        "56672#1",
        &["handshake ended +998.221 ms, first FIN +999.008 ms by the producer"],
    );
    assert_eq!(
        states(&report, "56672#1"),
        "producer's socket at the deadline: UNCERTAIN | \
         during the reading: no longer ESTABLISHED | port not read"
    );
    let summary = "at the deadline, sockets that can have been ESTABLISHED:";
    assert!(lines(&report, summary)[0].ends_with("56672#1 (UNCERTAIN)"));

    // The margin is 1.001 ms. Just before it the socket had left; after the
    // deadline the FIN says nothing of the moment before it.
    let margin = GUARD + 1_000;
    let before = trace(DEADLINE - margin - 1);
    assert!(lines(&before, summary)[0].ends_with(": none"));
    for (fin, said) in [
        (DEADLINE - margin, UNCERTAIN),
        (DEADLINE + margin, UNCERTAIN),
        (DEADLINE + margin + 1, UNCERTAIN),
    ] {
        let said = format!("deadline: {said} |");
        assert!(
            states(&trace(fin), "56672#1").contains(&said),
            "FIN at {fin}"
        );
    }
}

/// An empty reading that began after the deadline: neither the state at the
/// deadline nor the absence of the port all along follows from it.
#[test]
fn a5_trace_an_empty_reading_shows_one_moment_only() {
    let mut file = File::new();
    file.open(1_036 * MS, CLIENT, 7_000);
    file.close(1_039 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_041 * MS, &[])).report();
    assert_eq!(
        lines(&report, "during the reading:"),
        ["A5 TRACE during the reading: 5 packets seen, on ports {38474}; ports read: {}; ss looked \
          at one moment between the two, so this does NOT show that no port was there throughout"]
    );
    assert_eq!(
        states(&report, "38474#1"),
        "producer's socket at the deadline: not ESTABLISHED yet | \
         during the reading: UNCERTAIN | port not read"
    );

    // Begun before the deadline, no FIN by the end of the reading: the empty
    // reading does not say what the state was at the deadline.
    let mut file = File::new();
    file.open(990 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_041 * MS, &[])).report();
    assert!(states(&report, "38474#1").starts_with("producer's socket at the deadline: UNCERTAIN"));
    assert!(lines(&report, "during the reading: 0 packets seen, on ports {}").len() == 1);

    // It does show the socket out by its end, not before: a socket enters
    // ESTABLISHED once. An earlier reading like it settles the deadline.
    let shown = "out of ESTABLISHED by +1041.000 ms, from a reading without its port";
    says(&report, "38474#1", &[shown, "reading: UNCERTAIN |"]);
    let mut run = evidence(&file, reading(1_035 * MS, 1_041 * MS, &[]));
    run.readings.insert(1, reading(992 * MS, 1_000 * MS, &[]));
    run.decisive = Some(2);
    let summary = "at the deadline, sockets that can have been ESTABLISHED: none";
    assert_eq!(lines(&run.report(), summary).len(), 1);
    // Not if it began before the handshake was known to have ended.
    run.readings[1].start = 990 * MS;
    assert_eq!(lines(&run.report(), summary).len(), 0);

    // Nothing near the deadline nor the reading: no connection is concerned.
    let mut file = File::new();
    file.open(900 * MS, CLIENT, 7_000);
    file.close(904 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_041 * MS, &[])).report();
    assert!(
        lines(
            &report,
            "at the deadline, sockets that can have been ESTABLISHED: none"
        )
        .len()
            == 1
    );
    assert_eq!(lines(&report, "connection ").len(), 0);
}

// ── following a connection ───────────────────────────────────────────

#[test]
fn a5_trace_retransmissions_are_not_new_connections() {
    let mut file = File::new();
    let (follower, producer) = (Side::Follower, Side::Producer);
    file.packet(800 * MS, follower, CLIENT, SYN, [7_000, 0, 0]);
    file.packet(810 * MS, follower, CLIENT, SYN, [7_000, 0, 0]);
    file.packet(811 * MS, producer, CLIENT, SYN | ACK, [9_000, 7_001, 0]);
    file.packet(812 * MS, follower, CLIENT, ACK, [7_001, 9_001, 0]);
    // The producer sends its SYN-ACK again: it was not open there yet.
    file.packet(830 * MS, producer, CLIENT, SYN | ACK, [9_000, 7_001, 0]);
    file.packet(831 * MS, follower, CLIENT, ACK, [7_301, 9_001, 0]);
    // One FIN, sent whole, then again without the data before it.
    file.packet(850 * MS, producer, CLIENT, FIN | ACK, [9_001, 7_301, 90]);
    file.packet(870 * MS, producer, CLIENT, FIN | ACK, [9_091, 7_301, 0]);
    let clock = Clock::new(&[(0, WALL, 0)]).unwrap();
    let (packets, wrong) = packets(&file.0, PORT).unwrap();
    assert_eq!((packets.len(), wrong.len()), (8, 0));
    let all = connections(&packets, &clock);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].handshake, Some(831 * MS));
    assert_eq!(all[0].ending.map(|e| e.at), Some(850 * MS));
    assert_eq!(all[0].retransmitted, 3);
}

#[test]
fn a5_trace_a_reused_port_is_another_connection() {
    // The first one is over before the reading: only the second can be meant.
    let mut file = File::new();
    file.open(700 * MS, CLIENT, 7_000);
    file.close(710 * MS, CLIENT, 7_000);
    file.open(1_040 * MS, CLIENT, 80_000);
    // The first one's FIN again, once the port serves the second.
    let late = [7_501, 7_001, 90];
    file.packet(1_045 * MS, Side::Producer, CLIENT, FIN | ACK, late);
    file.close(1_060 * MS, CLIENT, 80_000);
    let read = || reading(1_035 * MS, 1_055 * MS, &[CLIENT]);
    let report = evidence(&file, read()).report();
    assert!(lines(&report, "port ")[0].ends_with("connection 38474#2"));
    says(&report, "38474#2", &["first FIN +1060.000 ms"]);
    let clock = Clock::new(&[(0, WALL, 0)]).unwrap();
    let all = connections(&packets(&file.0, PORT).unwrap().0, &clock);
    let begun: Vec<_> = all.iter().map(|c| (c.nth, c.syn, c.first)).collect();
    assert_eq!(
        begun,
        [
            (1, Some(7_000), 700 * MS - 60_000),
            (2, Some(80_000), 1_040 * MS - 60_000)
        ]
    );
    // Its packet during the reading is shown, and does not bring it back.
    assert!(states(&report, "38474#1").ends_with(
        "during the reading: no longer ESTABLISHED | port read, but not for this connection"
    ));

    // No FIN was seen of the first, but the producer accepted another on the
    // port: it was over by then.
    let mut file = File::new();
    file.open(900 * MS, CLIENT, 7_000);
    file.open(950 * MS, CLIENT, 80_000);
    let report = evidence(&file, read()).report();
    let summary = "at the deadline, sockets that can have been ESTABLISHED:";
    assert!(lines(&report, summary)[0].ends_with(": 38474#2 (ESTABLISHED)"));

    // Both can be the one that was read: it does not choose.
    let mut file = File::new();
    file.open(900 * MS, CLIENT, 7_000);
    file.close(1_038 * MS, CLIENT, 7_000);
    file.open(1_045 * MS, CLIENT, 80_000);
    file.close(1_050 * MS, CLIENT, 80_000);
    let report = evidence(&file, read()).report();
    assert!(lines(&report, "port ")[0].contains("AMBIGUOUS"));
    assert!(lines(&report, "port ")[0].ends_with("one of 38474#1, 38474#2"));
    // Nor does it then say which one was ESTABLISHED.
    says(
        &report,
        "38474#1",
        &["deadline: UNCERTAIN |", "for this connection or another"],
    );
    says(
        &report,
        "38474#2",
        &["deadline: not ESTABLISHED yet |", "reading: UNCERTAIN |"],
    );
}

#[test]
fn a5_trace_a_connection_older_than_the_capture() {
    let mut file = File::new();
    file.packet(-300 * MS, Side::Follower, 47_352, ACK, [40, 50, 300]);
    file.packet(9 * MS, Side::Producer, 47_352, FIN | ACK, [50, 340, 0]);
    file.packet(9 * MS, Side::Follower, 47_352, RST, [340, 0, 0]);
    let clock = Clock::new(&[(0, WALL, 0)]).unwrap();
    let all = connections(&packets(&file.0, PORT).unwrap().0, &clock);
    assert_eq!(all.len(), 1);
    let limits = Limits {
        from: -8_000 * MS,
        to: 12_000 * MS,
        complete: true,
        margin: GUARD,
    };
    assert_eq!(limits.at(&all[0], DEADLINE), LEFT);
    // Listed before the withdrawal, it was ESTABLISHED until then at least.
    let mut all = all;
    assert_eq!(limits.at(&all[0], -4_000 * MS), UNCERTAIN);
    limits.compare(&mut all, &[reading(-40 * MS, -10 * MS, &[47_352])]);
    assert_eq!(limits.at(&all[0], -4_000 * MS), "ESTABLISHED");
    assert_eq!(limits.at(&all[0], -20 * MS), UNCERTAIN);
    let said = describe(&all[0], &limits);
    assert_eq!(
        said,
        "began before the capture, first FIN +9.000 ms by the producer, last packet +9.000 ms by the follower"
    );
}

#[test]
fn a5_trace_a_handshake_that_never_ends_is_not_open() {
    let mut file = File::new();
    file.packet(990 * MS, Side::Follower, CLIENT, SYN, [7_000, 0, 0]);
    file.packet(
        991 * MS,
        Side::Producer,
        CLIENT,
        SYN | ACK,
        [9_000, 7_001, 0],
    );
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    assert!(lines(&report, "port ")[0].contains("NOT EXPLAINED"));
    assert_eq!(lines(&report, "connection ").len(), 0);
}

// ── the order of events, and the clocks ──────────────────────────────

#[test]
fn a5_trace_events_too_close_to_order_are_uncertain() {
    let at_deadline = |opened: i64| {
        let mut file = File::new();
        file.open(opened, CLIENT, 7_000);
        file.close(1_050 * MS, CLIENT, 7_000);
        let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
        let line = lines(&report, "connection 38474#1").remove(0);
        line.split(" | ").nth(2).unwrap().replace("producer's socket ", "")
    };
    // The clocks are placed to 1 us here, and the margin is 1.001 ms.
    let margin = GUARD + 1_000;
    for (opened, said) in [
        (DEADLINE - margin - 1, "ESTABLISHED"),
        (DEADLINE - margin, UNCERTAIN),
        (DEADLINE, UNCERTAIN),
        (DEADLINE + margin, UNCERTAIN),
        (DEADLINE + margin + 1, NOT_YET),
    ] {
        assert_eq!(
            at_deadline(opened),
            format!("at the deadline: {said}"),
            "opened at {opened}"
        );
    }

    // The same for the reading's own ends.
    let mut file = File::new();
    file.open(1_067 * MS, CLIENT, 7_000);
    file.close(1_071 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT])).report();
    says(
        &report,
        "38474#1",
        &["deadline: not ESTABLISHED yet |", "reading: ESTABLISHED at"],
    );
}

#[test]
fn a5_trace_the_clocks_bound_the_place_of_a_packet() {
    // Three anchors around one difference of 1000: 1000 +-300, +-50, +-200.
    let around = |half: i64, at: i64| (at - half, 1_000 + i128::from(at), at + half);
    let anchors = [around(300_000, 0), around(50_000, 9), around(200_000, 20)];
    let clock = Clock::new(&anchors).unwrap();
    assert!(!clock.stepped);
    assert_eq!(clock.place(1_000), 0);
    assert_eq!(clock.error(), 51_000);

    // The wall clock was set 5 ms forward: every anchor stays covered.
    let clock = Clock::new(&[(0, WALL, 0), (MS, WALL + i128::from(6 * MS), MS)]).unwrap();
    assert!(clock.stepped);
    assert!(clock.error() >= 5 * MS / 2);
    assert!(Clock::new(&[]).is_none());

    let mut file = File::new();
    file.open(1_002 * MS, CLIENT, 7_000);
    let mut run = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[CLIENT]));
    says(
        &run.report(),
        "38474#1",
        &["deadline: not ESTABLISHED yet |"],
    );
    run.anchors.push((MS, WALL + i128::from(6 * MS), MS));
    let report = run.report();
    assert!(lines(&report, "clocks:")[0].contains("THE WALL CLOCK WAS SET"));
    says(&report, "38474#1", &["deadline: UNCERTAIN |"]);
}

#[test]
fn a5_trace_an_anchor_places_the_wall_clock() {
    let t0 = Instant::now();
    let anchors: Vec<_> = Anchor::many()
        .iter()
        .map(|a| {
            (
                since(t0, a.before),
                i128::try_from(a.wall.as_nanos()).unwrap(),
                since(t0, a.after),
            )
        })
        .collect();
    assert_eq!(anchors.len(), 32);
    assert!(anchors.iter().all(|a| 0 <= a.0 && a.0 <= a.2));
    assert_eq!(since(t0 + Duration::from_millis(5), t0), -5 * MS);
}

// ── the bench's verdict stays the bench's ────────────────────────────

#[test]
fn a5_trace_repeats_the_verdict_whatever_the_capture_says() {
    let mut open = File::new();
    open.open(980 * MS, CLIENT, 7_000);
    let nothing = File(Vec::new());
    for verdict in ["PASS", "FAIL", "INVALID"] {
        for file in [&open, &nothing] {
            for ports in [&[CLIENT][..], &[]] {
                let mut run = evidence(file, reading(1_035 * MS, 1_067 * MS, ports));
                run.verdict = verdict;
                let report = run.report();
                let first = format!(
                    "A5 TRACE with the other followers busy: the bench's verdict is {verdict}, \
                     as printed above; this trace does not change it"
                );
                assert_eq!(report.lines().next(), Some(first.as_str()));
                // The bench's own lines start with ACCEPT, and only they.
                assert!(report.lines().all(|l| l.starts_with("A5 TRACE ")));
            }
        }
    }
}

#[test]
fn a5_trace_an_open_connection_that_was_not_read_is_pointed_out() {
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    let report = evidence(&file, reading(1_035 * MS, 1_067 * MS, &[])).report();
    says(
        &report,
        "38474#1",
        &["port NOT READ, and NOT EXPLAINED", "deadline: UNCERTAIN |"],
    );
}

#[test]
fn a5_trace_a_reading_that_began_before_the_deadline_is_pointed_out() {
    let report = |start| {
        let file = File::new();
        evidence(&file, reading(start, 1_002 * MS, &[])).report()
    };
    let early = "it began BEFORE the deadline";
    assert!(lines(&report(996 * MS), "deadline")[0].contains(early));
    assert!(!lines(&report(1_000 * MS), "deadline")[0].contains(early));
}

/// The bench counts the ports of the reading that `read` gives back. Without a
/// capture, or with one that decides nothing, that count is the reading's own.
#[test]
fn a5_trace_the_reading_the_bench_counts_does_not_depend_on_the_capture() {
    let dir = std::env::temp_dir();
    for ports in [&[][..], &[CLIENT], &[CLIENT, 40_000]] {
        let taken: BTreeSet<u16> = ports.iter().copied().collect();
        // As the bench judges it.
        let verdict = |left: &BTreeSet<u16>| if left.is_empty() { "PASS" } else { "FAIL" };

        // No tcpdump at all: a namespace that does not exist.
        let mut trace = Trace {
            file: dir.join("a5-no-such-capture.pcap"),
            notes: dir.join("a5-no-such-capture.txt"),
            tcpdump: Err("tcpdump did not start in 5 s".to_string()),
            forward: PORT,
            from: Instant::now(),
            anchors: Anchor::many(),
            readings: Vec::new(),
            decisive: None,
        };
        let t0 = Instant::now();
        let given = trace.read(|| taken.clone());
        trace.decided();
        assert_eq!(given, taken);
        let report = trace.finish("no capture", verdict(&given), t0);
        let said = format!("the bench's verdict is {},", verdict(&taken));
        assert!(report.contains(&said), "{report}");
        assert_eq!(lines(&report, "capture: NONE,").len(), 1);

        // Two connections on the port, and an end in the margin.
        let mut file = File::new();
        file.open(900 * MS, CLIENT, 7_000);
        file.close(DEADLINE, CLIENT, 7_000);
        file.open(1_045 * MS, CLIENT, 80_000);
        let mut run = evidence(&file, reading(1_000 * MS, 1_055 * MS, ports));
        run.verdict = verdict(&taken);
        let report = run.report();
        assert!(report.contains("deadline: UNCERTAIN"), "{report}");
        assert!(report.contains(&said), "{report}");
    }
}

// ── the file ─────────────────────────────────────────────────────────

#[test]
fn a5_trace_notes_payload_and_unreadable_packets() {
    let mut file = File::new();
    file.open(980 * MS, CLIENT, 7_000);
    // One byte more than the headers.
    let mut longer = file.0.clone();
    let last = longer.len() - 54 - 8;
    longer[last..last + 4].copy_from_slice(&55u32.to_le_bytes());
    longer.push(0x17);
    let (read, wrong) = packets(&longer, PORT).unwrap();
    assert_eq!(read.len(), 3);
    assert_eq!(wrong, ["a packet was kept with 55 bytes"]);

    // Not IPv4.
    let mut other = file.0.clone();
    let frame = other.len() - 54;
    other[frame + 12] = 0x86;
    let (read, wrong) = packets(&other, PORT).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(wrong, ["1 packets could not be read"]);
}

#[test]
fn a5_trace_tcpdump_counts_tell_what_is_missing() {
    let said = |captured: u32, received: u32, dropped: u32| {
        format!(
            "listening on eth0, link-type EN10MB (Ethernet), snapshot length 54 bytes\n\
             {captured} packets captured\n{received} packets received by filter\n\
             {dropped} packets dropped by kernel\n"
        )
    };
    assert!(missing(&said(12, 12, 0), 12).is_empty());
    assert_eq!(
        missing(&said(9, 12, 3), 9),
        [
            "the kernel dropped 3 packets",
            "12 packets matched the filter, 9 are in the file"
        ]
    );
    assert_eq!(
        missing("tcpdump: eth0: No such device exists", 0),
        ["tcpdump did not report its counts"]
    );
}
