//! The SLCAN driver against a simulated CANable.

use std::time::Duration;

use patina_core::CanFrame;
use patina_transport::{
    CanChannel, CanConfig, TransportError,
    mock_slcan::{Firmware, MockState, mock_adapter},
    slcan::SlcanChannel,
};

const T: Duration = Duration::from_millis(200);

/// The frame logged from the truck: 0x174 with B3 = 0x43 (target 4, engaged 3).
fn logged_174() -> CanFrame {
    CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43, 0x05, 0x00, 0x00, 0x00])
}

#[test]
fn canable2_opens_listen_only_with_l() {
    let (stream, dev) = mock_adapter(Firmware::Canable2);
    let ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    assert_eq!(dev.state(), MockState::ListenOnly);
    assert_eq!(dev.bitrate_code(), Some(6));
    assert!(dev.commands().contains(&"L".to_string()));
    assert!(!dev.commands().contains(&"O".to_string()), "never opens in normal mode");
    assert_eq!(ch.info().firmware.as_deref(), Some("Vmock-canable2"));
    assert_eq!(ch.info().settings, "500 kbit/s, listen-only");
}

#[test]
fn original_firmware_falls_back_to_m1_then_o() {
    let (stream, dev) = mock_adapter(Firmware::CanableOriginal);
    let _ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(125_000)).unwrap();
    assert_eq!(dev.state(), MockState::ListenOnly);
    assert_eq!(dev.bitrate_code(), Some(4));
    let cmds = dev.commands();
    let pos = |c: &str| cmds.iter().position(|x| x == c).unwrap();
    assert!(pos("L") < pos("M1") && pos("M1") < pos("O"), "{cmds:?}");
}

#[test]
fn receives_frames_reassembled_from_small_reads() {
    let (stream, dev) = mock_adapter(Firmware::Canable2);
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
    let (stream, dev) = mock_adapter(Firmware::Canable2);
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
    let (stream, dev) = mock_adapter(Firmware::Canable2);
    let mut ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
    let err = ch.send(&logged_174()).unwrap_err();
    assert!(matches!(err, TransportError::Unsupported(_)), "{err}");
    assert!(dev.transmitted().is_empty(), "nothing reached the bus");
}

#[test]
fn normal_mode_transmits_and_ignores_acks() {
    let (stream, dev) = mock_adapter(Firmware::Canable2);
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
    let (stream, dev) = mock_adapter(Firmware::Canable2);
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
    let (stream, dev) = mock_adapter(Firmware::Canable2);
    let err = SlcanChannel::open(stream, "MOCK", CanConfig::listen(33_333)).err().unwrap();
    assert!(matches!(err, TransportError::Unsupported(_)));
    assert!(dev.commands().is_empty());
}

#[test]
fn drop_closes_the_channel() {
    let (stream, dev) = mock_adapter(Firmware::Canable2);
    {
        let _ch = SlcanChannel::open(stream, "MOCK", CanConfig::listen(500_000)).unwrap();
        assert_eq!(dev.state(), MockState::ListenOnly);
    }
    assert_eq!(dev.state(), MockState::Closed);
}
