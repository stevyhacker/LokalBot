use std::io::Cursor;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::fast_tuning;
use crate::keys::key_array;
use crate::messages::Message;
use crate::wire::{
    FrameAssembler, MAX_FRAME_PAYLOAD, MAX_FRAMES_PER_MESSAGE, MAX_MESSAGE, PacketReader, RawConn,
    deflate, encode_packet, inflate, pairing_handshake, parse_message, session_handshake,
    split_frames,
};
use crate::{SyncError, generate_static_key};

#[test]
fn packets_are_length_prefixed_and_split_from_a_stream() {
    let mut stream = Vec::new();
    stream.extend(encode_packet(b"one").unwrap());
    stream.extend(encode_packet(b"").unwrap());
    stream.extend(encode_packet(&[7u8; 65_535]).unwrap());
    assert_eq!(&stream[..5], &[0, 3, b'o', b'n', b'e']);
    let mut reader = PacketReader::default();
    let mut source = Cursor::new(stream);
    assert_eq!(reader.read(&mut source).unwrap().unwrap(), b"one");
    assert_eq!(reader.read(&mut source).unwrap().unwrap(), b"");
    assert_eq!(
        reader.read(&mut source).unwrap().unwrap(),
        vec![7u8; 65_535]
    );
    assert!(reader.read(&mut source).is_err());
    assert!(encode_packet(&[0; 65_536]).is_err());
}

#[test]
fn a_partial_packet_survives_a_read_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut writer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut reader_stream, _) = listener.accept().unwrap();
    reader_stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let packet = encode_packet(b"hello world").unwrap();
    use std::io::Write as _;
    writer.write_all(&packet[..4]).unwrap();
    let mut reader = PacketReader::default();
    assert_eq!(reader.read(&mut reader_stream).unwrap(), None);
    writer.write_all(&packet[4..]).unwrap();
    let mut got = None;
    for _ in 0..40 {
        got = reader.read(&mut reader_stream).unwrap();
        if got.is_some() {
            break;
        }
    }
    assert_eq!(got.unwrap(), b"hello world");
}

struct Trickle {
    reads: usize,
}

impl std::io::Read for Trickle {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        buffer[0] = 0xFF;
        self.reads += 1;
        Ok(1)
    }
}

#[test]
fn a_trickled_packet_stops_at_the_deadline() {
    let mut reader = PacketReader::default();
    let mut source = Trickle { reads: 0 };
    let passed = Instant::now();
    assert_eq!(reader.read_until(&mut source, Some(passed)).unwrap(), None);
    assert_eq!(source.reads, 1);
    assert_eq!(reader.read(&mut source).unwrap().unwrap().len(), 65_535);
    assert_eq!(source.reads, 2 + 65_535);
}

#[test]
fn the_handshake_timeout_holds_against_a_peer_that_trickles_bytes() {
    let mut tuning = fast_tuning();
    tuning.handshake_timeout = Duration::from_millis(300);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut writer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut conn = RawConn::new(stream, &tuning).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let trickle = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            use std::io::Write as _;
            let _ = writer.write_all(&[0xFF, 0xFF]);
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(4) && !stop.load(Ordering::SeqCst) {
                if writer.write_all(&[0]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    };
    let started = Instant::now();
    let result = conn.recv_packet();
    let waited = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    trickle.join().unwrap();
    assert!(result.is_err());
    assert!(waited < Duration::from_secs(2), "waited {waited:?}");
}

#[test]
fn messages_split_into_frames_of_at_most_60000_bytes() {
    let small = split_frames(b"{\"type\":\"ping\"}");
    assert_eq!(small.len(), 1);
    assert_eq!(small[0][0], 0);

    let message: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let frames = split_frames(&message);
    assert_eq!(frames.len(), 3);
    assert_eq!(frames.iter().map(|f| f[0]).collect::<Vec<_>>(), [1, 1, 0]);
    assert_eq!(
        frames.iter().map(|f| f.len() - 1).collect::<Vec<_>>(),
        [MAX_FRAME_PAYLOAD, MAX_FRAME_PAYLOAD, 30_000]
    );
    let exact = split_frames(&vec![1u8; MAX_FRAME_PAYLOAD]);
    assert_eq!(exact.len(), 1);

    let mut assembler = FrameAssembler::default();
    assert_eq!(assembler.push(&frames[0]).unwrap(), None);
    assert_eq!(assembler.push(&frames[1]).unwrap(), None);
    assert_eq!(assembler.push(&frames[2]).unwrap().unwrap(), message);
    assert_eq!(
        assembler.push(&small[0]).unwrap().unwrap(),
        b"{\"type\":\"ping\"}"
    );
}

#[test]
fn malformed_frames_are_protocol_errors() {
    let mut assembler = FrameAssembler::default();
    assert!(matches!(assembler.push(&[]), Err(SyncError::Protocol(_))));
    let mut oversized = vec![0u8];
    oversized.extend(vec![0u8; MAX_FRAME_PAYLOAD + 1]);
    assert!(matches!(
        assembler.push(&oversized),
        Err(SyncError::Protocol(_))
    ));
    assert!(matches!(
        parse_message(b"not json"),
        Err(SyncError::Protocol(_))
    ));
}

#[test]
fn unknown_message_types_and_fields_are_ignored() {
    assert_eq!(
        parse_message(br#"{"type":"futureThing","x":1}"#).unwrap(),
        Message::Unknown
    );
    assert_eq!(
        parse_message(br#"{"type":"ping","extra":true}"#).unwrap(),
        Message::Ping
    );
    let hello = parse_message(
        br#"{"type":"hello","protocolVersion":1,"schemaVersion":1,"deviceId":"d","cursor":7,"purpose":"ask","new":[]}"#,
    )
    .unwrap();
    assert_eq!(
        hello,
        Message::Hello {
            protocol_version: 1,
            schema_version: 1,
            device_id: "d".into(),
            cursor: 7,
            purpose: "ask".into(),
            deflate: false,
            resume: None,
        }
    );
    let plain = serde_json::to_string(&hello).unwrap();
    assert!(!plain.contains("deflate"), "{plain}");
    let offer = parse_message(
        br#"{"type":"hello","protocolVersion":1,"schemaVersion":1,"deviceId":"d","deflate":true}"#,
    )
    .unwrap();
    assert!(matches!(offer, Message::Hello { deflate: true, .. }));
    let json = serde_json::to_value(Message::OpResult {
        op_id: "o".into(),
        status: "applied".into(),
        message: None,
    })
    .unwrap();
    assert_eq!(
        json,
        json!({ "type": "opResult", "opId": "o", "status": "applied" })
    );
    let json = serde_json::to_value(Message::Welcome {
        mac_name: "M".into(),
        server_time: "t".into(),
        manifest: None,
    })
    .unwrap();
    assert_eq!(
        json,
        json!({ "type": "welcome", "macName": "M", "serverTime": "t", "manifest": null })
    );
}

fn session_pair() -> (
    (std::sync::Arc<crate::wire::Channel>, crate::wire::Inbox),
    (std::sync::Arc<crate::wire::Channel>, crate::wire::Inbox),
) {
    let tuning = fast_tuning();
    let mac = generate_static_key();
    let phone = generate_static_key();
    let mac_private = key_array(&mac.private_key, "k").unwrap();
    let mac_public = key_array(&mac.public_key, "k").unwrap();
    let phone_private = key_array(&phone.private_key, "k").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let responder = {
        let tuning = tuning.clone();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut conn = RawConn::new(stream, &tuning).unwrap();
            let mut handshake = session_handshake(&mac_private, None).unwrap();
            conn.read_handshake(&mut handshake).unwrap();
            conn.write_handshake(&mut handshake).unwrap();
            conn.into_channel(handshake.into_transport_mode().unwrap())
                .unwrap()
        })
    };
    let mut conn = RawConn::new(TcpStream::connect(address).unwrap(), &tuning).unwrap();
    let mut handshake = session_handshake(&phone_private, Some(&mac_public)).unwrap();
    conn.write_handshake(&mut handshake).unwrap();
    conn.read_handshake(&mut handshake).unwrap();
    let phone_side = conn
        .into_channel(handshake.into_transport_mode().unwrap())
        .unwrap();
    (phone_side, responder.join().unwrap())
}

#[test]
fn encrypted_channels_carry_multi_frame_messages() {
    let tuning = fast_tuning();
    let ((phone, mut phone_inbox), (mac, mut mac_inbox)) = session_pair();
    let big = "x".repeat(200_000);
    let request = json!({ "requestId": "r", "question": big });
    phone
        .send(&Message::Ask {
            request: request.clone(),
        })
        .unwrap();
    phone.send(&Message::Ping).unwrap();
    assert_eq!(
        mac_inbox.recv(&mac, &tuning, None).unwrap(),
        Message::Ask { request }
    );
    assert_eq!(mac_inbox.recv(&mac, &tuning, None).unwrap(), Message::Ping);

    mac.send(&Message::Revoked).unwrap();
    assert_eq!(
        phone_inbox.recv(&phone, &tuning, None).unwrap(),
        Message::Revoked
    );

    mac.close();
    assert!(phone_inbox.recv(&phone, &tuning, None).is_err());
    assert!(mac.send(&Message::Ping).is_err());
}

#[test]
fn transport_messages_cannot_be_replayed_or_altered() {
    let mac = generate_static_key();
    let phone = generate_static_key();
    let mac_private = key_array(&mac.private_key, "k").unwrap();
    let mac_public = key_array(&mac.public_key, "k").unwrap();
    let phone_private = key_array(&phone.private_key, "k").unwrap();
    let mut initiator = session_handshake(&phone_private, Some(&mac_public)).unwrap();
    let mut responder = session_handshake(&mac_private, None).unwrap();
    let mut buffer = vec![0u8; 65_535];
    let mut scratch = vec![0u8; 65_535];
    let n = initiator.write_message(&[], &mut buffer).unwrap();
    responder.read_message(&buffer[..n], &mut scratch).unwrap();
    let n = responder.write_message(&[], &mut buffer).unwrap();
    initiator.read_message(&buffer[..n], &mut scratch).unwrap();
    let mut sender = initiator.into_transport_mode().unwrap();
    let mut receiver = responder.into_transport_mode().unwrap();

    let n = sender.write_message(b"\x00first", &mut buffer).unwrap();
    let first = buffer[..n].to_vec();
    let n = sender.write_message(b"\x00second", &mut buffer).unwrap();
    let second = buffer[..n].to_vec();

    assert!(receiver.read_message(&first, &mut scratch).is_ok());
    assert!(receiver.read_message(&first, &mut scratch).is_err());

    let mut tampered = second.clone();
    tampered[3] ^= 1;
    assert!(receiver.read_message(&tampered, &mut scratch).is_err());
    let n = receiver.read_message(&second, &mut scratch).unwrap();
    assert_eq!(&scratch[..n], b"\x00second");
}

#[test]
fn a_pairing_handshake_with_the_wrong_psk_fails_on_the_mac() {
    let mac = generate_static_key();
    let phone = generate_static_key();
    let mac_private = key_array(&mac.private_key, "k").unwrap();
    let phone_private = key_array(&phone.private_key, "k").unwrap();
    let mut initiator = pairing_handshake(true, &phone_private, &[1; 32]).unwrap();
    let mut responder = pairing_handshake(false, &mac_private, &[2; 32]).unwrap();
    let mut buffer = vec![0u8; 65_535];
    let mut scratch = vec![0u8; 65_535];
    let n = initiator.write_message(&[], &mut buffer).unwrap();
    responder.read_message(&buffer[..n], &mut scratch).unwrap();
    let n = responder.write_message(&[], &mut buffer).unwrap();
    initiator.read_message(&buffer[..n], &mut scratch).unwrap();
    assert_eq!(initiator.get_remote_static().unwrap(), &mac.public_key[..]);
    let n = initiator.write_message(&[], &mut buffer).unwrap();
    assert!(responder.read_message(&buffer[..n], &mut scratch).is_err());
}

fn is_protocol_error<T>(result: crate::error::Result<T>) -> bool {
    matches!(result, Err(SyncError::Protocol(_)))
}

#[test]
fn a_compressed_message_expands_to_the_limit_and_no_further() {
    let message = vec![b'a'; 100_000];
    let packed = deflate(&message).unwrap();
    assert!(packed.len() < 1_000);
    assert_eq!(inflate(&packed, 100_000).unwrap(), message);
    assert!(is_protocol_error(inflate(&packed, 99_999)));
    assert_eq!(inflate(&deflate(b"").unwrap(), 0).unwrap(), b"");
}

#[test]
fn a_decompression_bomb_is_rejected_not_truncated() {
    let push_all = |message: &[u8]| {
        let mut assembler = FrameAssembler::default();
        assembler.accept_deflate();
        let mut last = Ok(None);
        for mut frame in split_frames(&deflate(message).unwrap()) {
            frame[0] |= 2;
            last = assembler.push(&frame);
        }
        last
    };
    let largest = vec![b' '; MAX_MESSAGE];
    assert_eq!(push_all(&largest).unwrap().unwrap().len(), MAX_MESSAGE);
    let bomb = vec![b' '; MAX_MESSAGE + 1];
    assert!(is_protocol_error(push_all(&bomb)));
}

#[test]
fn damaged_compressed_messages_are_protocol_errors() {
    let message: Vec<u8> = (0..20_000u32)
        .flat_map(|i| {
            (i.wrapping_mul(2_654_435_761) >> 12)
                .to_string()
                .into_bytes()
        })
        .collect();
    let packed = deflate(&message).unwrap();
    for cut in [
        0,
        1,
        2,
        packed.len() / 2,
        packed.len() - 4,
        packed.len() - 1,
    ] {
        assert!(
            is_protocol_error(inflate(&packed[..cut], MAX_MESSAGE)),
            "{cut}"
        );
    }
    for at in [0, 1, packed.len() / 2, packed.len() - 1] {
        let mut corrupt = packed.clone();
        corrupt[at] ^= 0x55;
        assert!(is_protocol_error(inflate(&corrupt, MAX_MESSAGE)), "{at}");
    }
    let mut trailing = packed.clone();
    trailing.push(0);
    assert!(is_protocol_error(inflate(&trailing, MAX_MESSAGE)));
    assert!(is_protocol_error(inflate(&message, MAX_MESSAGE)));
}

#[test]
fn a_compressed_message_is_refused_unless_it_was_offered() {
    let mut frame = vec![2];
    frame.extend(deflate(b"{\"type\":\"ping\"}").unwrap());
    assert!(is_protocol_error(FrameAssembler::default().push(&frame)));
    let mut assembler = FrameAssembler::default();
    assembler.accept_deflate();
    assert_eq!(
        assembler.push(&frame).unwrap().unwrap(),
        b"{\"type\":\"ping\"}"
    );
}

#[test]
fn every_frame_of_a_message_must_agree_on_compression() {
    let body = b"two parts";
    let packed = deflate(body).unwrap();
    for (first, last, bytes) in [(3, 0, body.as_slice()), (1, 2, packed.as_slice())] {
        let mut assembler = FrameAssembler::default();
        assembler.accept_deflate();
        assert!(assembler.push(&[first, bytes[0]]).unwrap().is_none());
        let mut final_frame = vec![last];
        final_frame.extend_from_slice(&bytes[1..]);
        assert!(is_protocol_error(assembler.push(&final_frame)));
    }
    let mut assembler = FrameAssembler::default();
    assembler.accept_deflate();
    assert!(assembler.push(&[3, packed[0]]).unwrap().is_none());
    let mut final_frame = vec![2];
    final_frame.extend_from_slice(&packed[1..]);
    assert_eq!(assembler.push(&final_frame).unwrap().unwrap(), body);
    assert_eq!(assembler.push(&[0, 42]).unwrap().unwrap(), [42]);
}

#[test]
fn zero_byte_continuation_frames_and_frame_floods_are_protocol_errors() {
    let mut assembler = FrameAssembler::default();
    assert!(is_protocol_error(assembler.push(&[1])));

    let mut flooded = FrameAssembler::default();
    for _ in 0..MAX_FRAMES_PER_MESSAGE {
        assert_eq!(flooded.push(&[1, b'a']).unwrap(), None);
    }
    assert!(is_protocol_error(flooded.push(&[1, b'a'])));

    let tuning = fast_tuning();
    let ((phone, _phone_inbox), (mac, mut mac_inbox)) = session_pair();
    phone.send_raw_frame(&[1]).unwrap();
    let started = Instant::now();
    let result = mac_inbox.recv(&mac, &tuning, Some(Instant::now() + Duration::from_secs(2)));
    assert!(is_protocol_error(result));
    assert!(started.elapsed() < Duration::from_secs(1));
}
