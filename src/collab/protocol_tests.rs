//! Unit tests of `protocol`.

use super::*;
use crate::collab::doc;
use proptest::prelude::*;
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::{Doc, StateVector};

/// A document with one paragraph per line, as a browser would hold it.
fn client_doc(id: u64, text: &str) -> Doc {
    let d = Doc::with_client_id(id);
    let frag = doc::fragment(&d);
    {
        let mut txn = d.transact_mut();
        for line in text.split('\n') {
            frag.push_back(
                &mut txn,
                XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(line).into()]),
            );
        }
    }
    d
}

fn server() -> Awareness {
    let d = Doc::with_client_id(1);
    doc::fragment(&d);
    Awareness::new(d)
}

fn update_of(d: &Doc) -> Vec<u8> {
    d.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// A presence update of client `id` as its browser would send it.
fn presence(id: u64, state: &str) -> Vec<u8> {
    let mut aw = Awareness::new(Doc::with_client_id(id));
    if state == "null" {
        aw.clean_local_state();
    } else {
        aw.set_local_state_raw(state.to_string());
    }
    Message::Awareness(aw.update().unwrap()).encode_v1()
}

fn text(aw: &Awareness) -> String {
    doc::projection(aw.doc())
}

fn one(frames: &[Vec<u8>]) -> Message {
    assert_eq!(frames.len(), 1, "{frames:?}");
    let mut m = decode_frame(&frames[0]).unwrap();
    assert_eq!(m.len(), 1);
    m.remove(0)
}

#[test]
fn every_message_type_decodes_and_encodes_back() {
    let d = client_doc(7, "hello");
    let sv = d.transact().state_vector();
    let update = update_of(&d);
    let aw_update = {
        let mut aw = Awareness::new(Doc::with_client_id(7));
        aw.set_local_state_raw("{\"user\":\"ada\"}".to_string());
        aw.update().unwrap()
    };
    let messages = vec![
        Message::Sync(SyncMessage::SyncStep1(sv)),
        Message::Sync(SyncMessage::SyncStep2(update.clone())),
        Message::Sync(SyncMessage::Update(update)),
        Message::Awareness(aw_update),
        Message::AwarenessQuery,
        Message::Auth(None),
        Message::Auth(Some("denied".into())),
        Message::Custom(42, vec![1, 2, 3]),
    ];
    for m in &messages {
        let bytes = m.encode_v1();
        assert_eq!(decode_frame(&bytes).unwrap(), vec![m.clone()], "{m:?}");
    }
    // Several messages in one frame come out in order; an empty frame holds none.
    let frame: Vec<u8> = messages.iter().flat_map(|m| m.encode_v1()).collect();
    assert_eq!(decode_frame(&frame).unwrap(), messages);
    assert_eq!(decode_frame(&[]).unwrap(), vec![]);
}

#[test]
fn truncated_and_malformed_frames_are_errors() {
    let d = client_doc(7, "hello world");
    let frames = [
        Message::Sync(SyncMessage::SyncStep1(d.transact().state_vector())).encode_v1(),
        Message::Sync(SyncMessage::Update(update_of(&d))).encode_v1(),
        presence(7, "{\"a\":1}"),
        Message::Auth(Some("why".into())).encode_v1(),
    ];
    for frame in &frames {
        // Every proper prefix is refused: the frame promises more than it holds.
        for cut in 1..frame.len() {
            assert!(
                decode_frame(&frame[..cut]).is_err(),
                "{:?} cut at {cut}",
                frame
            );
        }
    }
    // A sync message of a kind that does not exist; a length that runs past the end; a
    // number that never ends.
    for bad in [
        &[0u8, 9][..],
        &[0, 2, 200, 1, 2],
        &[0xff; 12],
        &[
            1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80,
        ],
    ] {
        assert!(decode_frame(bad).is_err(), "{bad:?}");
    }
    // A well-formed frame around an update that is none: decoding the frame works,
    // applying it is the error.
    let frame = Message::Sync(SyncMessage::Update(vec![9, 9, 9])).encode_v1();
    assert!(decode_frame(&frame).is_ok());
    let mut aw = server();
    assert!(handle_frame(&mut aw, &frame, true, &mut HashSet::new()).is_err());
    assert!(decode_update(&[9, 9, 9]).is_err());
    assert!(decode_update(&[]).is_err());
    // A client id outside the 53 bits the library allows trips an assertion inside it;
    // that, too, is an error and not a panic.
    let wide = [1, 1, 0, 0, 64, 128, 128, 128, 128, 128, 128, 128, 16, 0];
    let _ = doc::load(&wide);
    let frame = Message::Sync(SyncMessage::Update(wide.to_vec())).encode_v1();
    let _ = handle_frame(&mut aw, &frame, true, &mut HashSet::new());
    assert_eq!(text(&aw), "");
}

#[test]
fn a_new_connection_is_greeted_with_the_state_vector_and_presence() {
    let mut aw = server();
    let g = greeting(&aw);
    assert!(
        matches!(one(&g), Message::Sync(SyncMessage::SyncStep1(sv)) if sv == aw.doc().transact().state_vector())
    );
    // With someone present, the presence follows.
    let mut clients = HashSet::new();
    handle_frame(
        &mut aw,
        &presence(7, "{\"user\":\"ada\"}"),
        true,
        &mut clients,
    )
    .unwrap();
    let g = greeting(&aw);
    assert_eq!(g.len(), 2);
    let m = decode_frame(&g[1]).unwrap();
    assert!(
        matches!(&m[0], Message::Awareness(u) if u.clients.len() == 1 && u.clients.values().next().unwrap().json.as_ref() == "{\"user\":\"ada\"}")
    );
}

#[test]
fn a_writer_syncs_both_ways() {
    let mut aw = server();
    let mut clients = HashSet::new();
    let browser = client_doc(7, "from the browser");

    // The browser's update is applied, passed on to the others, and not echoed.
    let frame = Message::Sync(SyncMessage::Update(update_of(&browser))).encode_v1();
    let out = handle_frame(&mut aw, &frame, true, &mut clients).unwrap();
    assert!(out.changed && out.replies.is_empty());
    assert_eq!(out.broadcast, vec![frame.clone()]);
    assert_eq!(text(&aw), "from the browser");
    // The same update again changes nothing and is not passed on.
    let out = handle_frame(&mut aw, &frame, true, &mut clients).unwrap();
    assert_eq!(out, Outcome::default());
    // Sync step 2 (the answer to our greeting) is an update like any other.
    let other = client_doc(8, "second");
    let frame = Message::Sync(SyncMessage::SyncStep2(update_of(&other))).encode_v1();
    let out = handle_frame(&mut aw, &frame, true, &mut clients).unwrap();
    assert!(out.changed);
    assert!(matches!(
        one(&out.broadcast),
        Message::Sync(SyncMessage::Update(_))
    ));
    assert!(text(&aw).contains("second") && text(&aw).contains("from the browser"));

    // Sync step 1 is answered with what the asker lacks.
    let empty = Doc::with_client_id(9);
    doc::fragment(&empty);
    let ask = Message::Sync(SyncMessage::SyncStep1(empty.transact().state_vector())).encode_v1();
    let out = handle_frame(&mut aw, &ask, true, &mut clients).unwrap();
    assert!(!out.changed && out.broadcast.is_empty());
    let Message::Sync(SyncMessage::SyncStep2(diff)) = one(&out.replies) else {
        panic!()
    };
    empty
        .transact_mut()
        .apply_update(decode_update(&diff).unwrap())
        .unwrap();
    assert_eq!(doc::projection(&empty), text(&aw));

    // Messages the server has no use for are ignored.
    for m in [Message::Auth(None), Message::Custom(9, vec![1])] {
        assert_eq!(
            handle_frame(&mut aw, &m.encode_v1(), true, &mut clients).unwrap(),
            Outcome::default()
        );
    }
}

#[test]
fn a_read_only_connection_is_answered_but_its_updates_are_dropped() {
    let mut aw = server();
    let mut clients = HashSet::new();
    handle_frame(
        &mut aw,
        &Message::Sync(SyncMessage::Update(update_of(&client_doc(7, "kept")))).encode_v1(),
        true,
        &mut clients,
    )
    .unwrap();
    let before = doc::encode(aw.doc());

    let intruder = client_doc(8, "must not arrive");
    for m in [
        SyncMessage::Update(update_of(&intruder)),
        SyncMessage::SyncStep2(update_of(&intruder)),
    ] {
        let out =
            handle_frame(&mut aw, &Message::Sync(m).encode_v1(), false, &mut clients).unwrap();
        assert_eq!(out, Outcome::default());
    }
    assert_eq!(doc::encode(aw.doc()), before);
    assert_eq!(text(&aw), "kept");
    // Not even looked at: bytes that are no update do not end a read-only connection.
    let junk = Message::Sync(SyncMessage::Update(vec![9, 9, 9])).encode_v1();
    assert_eq!(
        handle_frame(&mut aw, &junk, false, &mut clients).unwrap(),
        Outcome::default()
    );

    // Sync requests are still answered, in full.
    let empty = Doc::with_client_id(9);
    doc::fragment(&empty);
    let ask = Message::Sync(SyncMessage::SyncStep1(empty.transact().state_vector())).encode_v1();
    let out = handle_frame(&mut aw, &ask, false, &mut clients).unwrap();
    let Message::Sync(SyncMessage::SyncStep2(diff)) = one(&out.replies) else {
        panic!()
    };
    empty
        .transact_mut()
        .apply_update(decode_update(&diff).unwrap())
        .unwrap();
    assert_eq!(doc::projection(&empty), "kept");
    // Presence works for readers as for writers.
    let out = handle_frame(
        &mut aw,
        &presence(8, "{\"user\":\"bob\"}"),
        false,
        &mut clients,
    )
    .unwrap();
    assert_eq!(
        (out.replies.len(), out.broadcast.len(), out.changed),
        (1, 1, false)
    );
    assert!(
        matches!(one(&handle_frame(&mut aw, &Message::AwarenessQuery.encode_v1(), false, &mut clients).unwrap().replies), Message::Awareness(u) if u.clients.len() == 1)
    );
    // In one frame: the update is dropped, the request after it answered.
    let mut frame = Message::Sync(SyncMessage::Update(update_of(&intruder))).encode_v1();
    frame.extend(ask);
    let out = handle_frame(&mut aw, &frame, false, &mut clients).unwrap();
    assert_eq!(
        (out.replies.len(), out.broadcast.len(), out.changed),
        (1, 0, false)
    );
    assert_eq!(text(&aw), "kept");
}

#[test]
fn presence_is_passed_on_remembered_and_removed_on_leaving() {
    let mut aw = server();
    let mut ada = HashSet::new();
    let mut bob = HashSet::new();
    let frame = presence(7, "{\"user\":\"ada\"}");
    let out = handle_frame(&mut aw, &frame, true, &mut ada).unwrap();
    // The sender gets its update back; the others get it too; the document is untouched.
    assert_eq!(out.replies, out.broadcast);
    assert!(!out.changed);
    assert_eq!(ada.len(), 1);
    handle_frame(&mut aw, &presence(8, "{\"user\":\"bob\"}"), true, &mut bob).unwrap();
    let Message::Awareness(all) = one(&handle_frame(
        &mut aw,
        &Message::AwarenessQuery.encode_v1(),
        true,
        &mut bob,
    )
    .unwrap()
    .replies) else {
        panic!()
    };
    assert_eq!(all.clients.len(), 2);

    // A client that withdraws its own presence is forgotten.
    let mut gone = Awareness::new(Doc::with_client_id(8));
    gone.set_local_state_raw("{}".to_string());
    gone.clean_local_state();
    let withdraw =
        Message::Awareness(gone.update_with_clients([ClientID::new(8)]).unwrap()).encode_v1();
    handle_frame(&mut aw, &withdraw, true, &mut bob).unwrap();
    assert!(bob.is_empty());
    assert_eq!(leave(&mut aw, &bob), None);

    // A connection that closes takes its presence with it and the others are told.
    let farewell = leave(&mut aw, &ada).expect("the others are told");
    let Message::Awareness(u) = one(&[farewell]) else {
        panic!()
    };
    assert_eq!(u.clients.len(), 1);
    assert_eq!(u.clients.values().next().unwrap().json.as_ref(), "null");
    assert_eq!(greeting(&aw).len(), 1);
}

#[test]
fn rights_are_read_again_on_a_permission_event_and_every_five_seconds() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let cases = [
        // (last check, now, pending permission events, due)
        (0, 0, 0, false),
        (0, 1, 0, false),
        (0, 4_999, 0, false),
        (0, 5_000, 0, true),
        (0, 5_001, 0, true),
        (0, 3_600_000, 0, true),
        // A permission change for the object or a container: at once.
        (0, 0, 1, true),
        (0, 1, 1, true),
        (0, 4_999, 3, true),
        (0, 5_000, 2, true),
        // Just checked: not again, however long the connection has been open.
        (60_000, 60_000, 0, false),
        (60_000, 64_999, 0, false),
        (60_000, 65_000, 0, true),
        // A clock that steps back does not count as time passed.
        (10_000, 2_000, 0, false),
        (10_000, 2_000, 1, true),
    ];
    for (last, now, events, due) in cases {
        assert_eq!(
            recheck_due(at(last), at(now), events),
            due,
            "last {last} now {now} events {events}"
        );
    }
    assert_eq!(RECHECK_EVERY, Duration::from_secs(5));
}

proptest! {
    /// No frame, whatever its bytes, panics the decoder or the handler.
    #[test]
    fn arbitrary_frames_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..120), kind in 0u8..4, writer in any::<bool>()) {
        let mut aw = server();
        let _ = decode_frame(&bytes);
        // Also behind a valid header, so that the payload decoders are reached.
        let mut framed = match kind {
            0 => vec![0, 0],
            1 => vec![0, 1],
            2 => vec![0, 2],
            _ => vec![1],
        };
        framed.extend(&bytes);
        let _ = handle_frame(&mut aw, &framed, writer, &mut HashSet::new());
        let _ = handle_frame(&mut aw, &Message::Sync(SyncMessage::Update(bytes.clone())).encode_v1(), writer, &mut HashSet::new());
        let _ = decode_update(&bytes);
        // The room is still usable afterwards.
        prop_assert!(!greeting(&aw).is_empty());
    }

    /// What any number of writers send converges on the server, and a reader's updates
    /// in between leave no trace.
    #[test]
    fn writers_converge_and_readers_change_nothing(lines in proptest::collection::vec("[a-z]{1,8}", 1..5)) {
        let mut aw = server();
        let mut clients = HashSet::new();
        for (i, line) in lines.iter().enumerate() {
            let d = client_doc(10 + i as u64, line);
            let frame = Message::Sync(SyncMessage::Update(update_of(&d))).encode_v1();
            let reader = client_doc(100 + i as u64, "READER");
            handle_frame(&mut aw, &Message::Sync(SyncMessage::Update(update_of(&reader))).encode_v1(), false, &mut clients).unwrap();
            prop_assert!(handle_frame(&mut aw, &frame, true, &mut clients).unwrap().changed);
        }
        let got = text(&aw);
        let mut got: Vec<&str> = got.split('\n').collect();
        let mut want: Vec<&str> = lines.iter().map(String::as_str).collect();
        got.sort_unstable();
        want.sort_unstable();
        prop_assert_eq!(got, want);
    }
}
