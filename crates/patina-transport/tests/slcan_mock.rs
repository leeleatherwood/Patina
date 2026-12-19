//! The SLCAN driver against a simulated CANable.

use std::time::Duration;

use patina_core::CanFrame;
use patina_transport::{
    CanChannel, CanConfig, TransportError,
    mock_slcan::{Firmware, MockState, mock_adapter},
    serial::ByteStream,
    slcan::SlcanChannel,
};

const T: Duration = Duration::from_millis(200);

/// The frame logged from the truck: 0x174 with B3 = 0x43 (target 4, engaged 3).
fn logged_174() -> CanFrame {
    CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43, 0x05, 0x00, 0x00, 0x00])
}

#[test]
fn opens_listen_only_with_l() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    assert_eq!(dev.state(), MockState::ListenOnly);
    assert_eq!(dev.bitrate_code(), Some(6));
    assert!(dev.commands().contains(&"L".to_string()));
    assert!(!dev.commands().contains(&"O".to_string()), "never opens in normal mode");
    assert_eq!(ch.info().firmware.as_deref(), Some("Vmock-lawicel"));
    assert_eq!(ch.info().settings, "500 kbit/s, listen-only");
}

#[test]
fn firmware_without_l_falls_back_to_m1_then_o() {
    let (stream, dev) = mock_adapter(Firmware::SilentMode);
    let _ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(125_000)).unwrap();
    assert_eq!(dev.state(), MockState::ListenOnly);
    assert_eq!(dev.bitrate_code(), Some(4));
    let cmds = dev.commands();
    let pos = |c: &str| cmds.iter().position(|x| x == c).unwrap();
    assert!(pos("L") < pos("M1") && pos("M1") < pos("O"), "{cmds:?}");
}

#[test]
fn receives_frames_reassembled_from_small_reads() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    dev.set_chunk(3);
    dev.set_timestamps(true);
    let ext = CanFrame::new_extended(0x18DA_F110, &[0x02, 0x10, 0x03]);
    dev.inject(&logged_174());
    dev.inject(&ext);

    let a = ch.recv(T).unwrap().expect("first frame");
    assert_eq!(a.frame, logged_174());
    assert_eq!(a.device_timestamp_ms, Some(0));
    let b = ch.recv(T).unwrap().expect("second frame");
    assert_eq!(b.frame, ext);
    assert_eq!(b.device_timestamp_ms, Some(1));
    assert!(ch.recv(Duration::from_millis(20)).unwrap().is_none());
}

#[test]
fn skips_garbage_fd_frames_and_bells() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    dev.inject_raw(b"t17\r\x07d1238AABBCCDDEEFF0011\rhello\r");
    dev.inject(&logged_174());
    assert_eq!(ch.recv(T).unwrap().unwrap().frame, logged_174());
    let s = ch.stats();
    assert_eq!(s.frames, 1);
    assert_eq!(s.malformed_lines, 1);
    assert_eq!(s.fd_frames_skipped, 1);
    assert_eq!(s.adapter_errors, 1);
}

#[test]
fn listen_only_refuses_to_transmit() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    let err = ch.send(&logged_174()).unwrap_err();
    assert!(matches!(err, TransportError::Unsupported(_)), "{err}");
    assert!(dev.transmitted().is_empty(), "nothing reached the bus");
}

#[test]
fn normal_mode_transmits_and_ignores_acks() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::normal(500_000)).unwrap();
    assert_eq!(dev.state(), MockState::Normal);
    let ext = CanFrame::new_extended(0x18DB_33F1, &[0x02, 0x01, 0x00]);
    ch.send(&logged_174()).unwrap();
    ch.send(&ext).unwrap();
    assert_eq!(dev.transmitted(), vec![logged_174(), ext]);
    // The adapter's z / Z acks are not mistaken for frames.
    dev.inject(&CanFrame::new(0x7E8, &[0x41]));
    assert_eq!(ch.recv(T).unwrap().unwrap().frame.id, 0x7E8);
}

#[test]
fn reopening_after_an_unclean_exit_works() {
    // A previous session left the adapter open and streaming.
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    std::mem::forget(ch); // no close: like a killed process
    dev.inject(&logged_174());
    assert_eq!(dev.state(), MockState::ListenOnly);

    let stream2 = dev.reopen();
    let mut ch = SlcanChannel::open(stream2, "MOCK", CanConfig::listen(250_000)).unwrap();
    assert_eq!(dev.bitrate_code(), Some(5));
    assert!(ch.recv(Duration::from_millis(20)).unwrap().is_none(), "stale frame flushed");
    ch.close().unwrap();
    assert_eq!(dev.state(), MockState::Closed);
}

#[test]
fn unsupported_bitrate_is_refused_before_touching_the_adapter() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let err = SlcanChannel::open(stream, "MOCK", CanConfig::listen(33_333)).err().unwrap();
    assert!(matches!(err, TransportError::Unsupported(_)));
    assert!(dev.commands().is_empty());
}

#[test]
fn drop_closes_the_channel() {
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    {
        let _ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
        assert_eq!(dev.state(), MockState::ListenOnly);
    }
    assert_eq!(dev.state(), MockState::Closed);
}

#[test]
fn stock_canable_opens_in_normal_mode_without_answering_commands() {
    let (stream, dev) = mock_adapter(Firmware::StockCanable);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::normal(500_000)).unwrap();
    assert_eq!(dev.state(), MockState::Normal);
    assert_eq!(dev.bitrate_code(), Some(6));
    assert_eq!(ch.info().firmware.as_deref(), Some("16e7497-dirty github.com/normaldotcom/canable2.git"));
    ch.send(&logged_174()).unwrap();
    assert_eq!(dev.transmitted(), vec![logged_174()]);
    dev.inject(&CanFrame::new(0x7E8, &[0x41]));
    assert_eq!(ch.recv(T).unwrap().unwrap().frame.id, 0x7E8);
    ch.close().unwrap();
    assert_eq!(dev.state(), MockState::Closed);
}

#[test]
fn stock_canable_refuses_listen_only_before_going_on_the_bus() {
    let (stream, dev) = mock_adapter(Firmware::StockCanable);
    let err = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).err().unwrap();
    assert!(matches!(&err, TransportError::Unsupported(m) if m.contains("mode=normal")), "{err}");
    assert_eq!(dev.state(), MockState::Closed);
    assert!(!dev.commands().contains(&"O".to_string()), "{:?}", dev.commands());
}

#[test]
fn stock_canable_has_no_800k() {
    let (stream, dev) = mock_adapter(Firmware::StockCanable);
    let err = SlcanChannel::open(stream, "MOCK", CanConfig::normal(800_000)).err().unwrap();
    assert!(matches!(err, TransportError::Unsupported(_)), "{err}");
    assert_eq!(dev.state(), MockState::Closed);
}

#[test]
fn reopening_never_repeats_the_last_frame() {
    // The stock firmware sends its last frame again on an empty line.
    let (stream, dev) = mock_adapter(Firmware::StockCanable);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::normal(500_000)).unwrap();
    ch.send(&logged_174()).unwrap();
    std::mem::forget(ch); // no close: like a killed process
    let _ch = SlcanChannel::open(dev.reopen(), "MOCK", CanConfig::normal(500_000)).unwrap();
    assert_eq!(dev.transmitted(), vec![logged_174()], "sent once");
    assert!(!dev.commands().contains(&String::new()));
}

#[test]
fn a_port_that_answers_nothing_is_not_an_adapter() {
    struct Mute;
    impl ByteStream for Mute {
        fn write_all(&mut self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn read_some(&mut self, _: &mut [u8], timeout: Duration) -> std::io::Result<usize> {
            std::thread::sleep(timeout);
            Ok(0)
        }
    }
    let err = SlcanChannel::open(Mute, "MOCK", CanConfig::normal(500_000)).err().unwrap();
    assert!(matches!(err, TransportError::Timeout(_)), "{err}");
}

#[test]
fn late_answers_to_the_first_close_are_not_taken_for_later_ones() {
    /// An adapter whose answers take longer than the driver first waits.
    struct Slow(patina_transport::mock_slcan::MockSlcanStream, std::time::Instant);
    impl ByteStream for Slow {
        fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            self.0.write_all(bytes)
        }
        fn read_some(&mut self, buf: &mut [u8], timeout: Duration) -> std::io::Result<usize> {
            let left = Duration::from_millis(100).saturating_sub(self.1.elapsed());
            if !left.is_zero() {
                std::thread::sleep(left.min(timeout));
                return Ok(0);
            }
            self.0.read_some(buf, timeout)
        }
    }
    let (stream, dev) = mock_adapter(Firmware::Lawicel);
    let ch = SlcanChannel::open(Slow(stream, std::time::Instant::now()), "MOCK", CanConfig::listen(500_000)).unwrap();
    assert_eq!(dev.state(), MockState::ListenOnly);
    assert_eq!(ch.info().firmware.as_deref(), Some("Vmock-lawicel"));
}
