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

fn conn(id: u64, can_write: bool) -> Conn {
    Conn {
        id,
        principal: Uuid::from_u128(id as u128),
        name: format!("user{id}"),
        can_write,
    }
}

/// One frame of a connection that is alone in its room.
fn hf(
    aw: &mut Awareness,
    data: &[u8],
    can_write: bool,
    clients: &mut HashSet<ClientID>,
) -> Result<Outcome, Refused> {
    handle_frame(
        aw,
        &mut Shared::default(),
        &conn(1, can_write),
        clients,
        data,
    )
}

fn update_of(d: &Doc) -> Vec<u8> {
    d.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// A presence update of client `id` as its browser would send it.
/// Every call is newer than the one before, as the updates of one browser are.
fn presence(id: u64, state: &str) -> Vec<u8> {
    static CLOCK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let clock = CLOCK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let entry = AwarenessUpdateEntry {
        clock,
        json: state.into(),
    };
    Message::Awareness(AwarenessUpdate {
        clients: HashMap::from([(ClientID::new(id), entry)]),
    })
    .encode_v1()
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
    assert!(hf(&mut aw, &frame, true, &mut HashSet::new()).is_err());
    assert!(decode_update(&[9, 9, 9]).is_err());
    assert!(decode_update(&[]).is_err());
    // A client id outside the 53 bits the library allows trips an assertion inside it;
    // that, too, is an error and not a panic.
    let wide = [1, 1, 0, 0, 64, 128, 128, 128, 128, 128, 128, 128, 16, 0];
    let _ = doc::load(&wide);
    let frame = Message::Sync(SyncMessage::Update(wide.to_vec())).encode_v1();
    let _ = hf(&mut aw, &frame, true, &mut HashSet::new());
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
    hf(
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
        matches!(&m[0], Message::Awareness(u) if u.clients.len() == 1 && u.clients.values().next().unwrap().json.contains("\"name\":\"user1\""))
    );
}

#[test]
fn a_writer_syncs_both_ways() {
    let mut aw = server();
    let mut clients = HashSet::new();
    let browser = client_doc(7, "from the browser");

    // The browser's update is applied, passed on to the others, and not echoed.
    let frame = Message::Sync(SyncMessage::Update(update_of(&browser))).encode_v1();
    let out = hf(&mut aw, &frame, true, &mut clients).unwrap();
    assert!(out.changed && out.replies.is_empty());
    assert_eq!(out.broadcast, vec![frame.clone()]);
    assert_eq!(text(&aw), "from the browser");
    // The same update again changes nothing and is not passed on.
    let out = hf(&mut aw, &frame, true, &mut clients).unwrap();
    assert_eq!(out, Outcome::default());
    // Sync step 2 (the answer to our greeting) is an update like any other.
    let other = client_doc(8, "second");
    let frame = Message::Sync(SyncMessage::SyncStep2(update_of(&other))).encode_v1();
    let out = hf(&mut aw, &frame, true, &mut clients).unwrap();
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
    let out = hf(&mut aw, &ask, true, &mut clients).unwrap();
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
            hf(&mut aw, &m.encode_v1(), true, &mut clients).unwrap(),
            Outcome::default()
        );
    }
}

#[test]
fn a_read_only_connection_is_answered_but_its_updates_are_dropped() {
    let mut aw = server();
    let mut clients = HashSet::new();
    hf(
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
        let out = hf(&mut aw, &Message::Sync(m).encode_v1(), false, &mut clients).unwrap();
        assert_eq!(out, Outcome::default());
    }
    assert_eq!(doc::encode(aw.doc()), before);
    assert_eq!(text(&aw), "kept");
    // Not even looked at: bytes that are no update do not end a read-only connection.
    let junk = Message::Sync(SyncMessage::Update(vec![9, 9, 9])).encode_v1();
    assert_eq!(
        hf(&mut aw, &junk, false, &mut clients).unwrap(),
        Outcome::default()
    );

    // Sync requests are still answered, in full.
    let empty = Doc::with_client_id(9);
    doc::fragment(&empty);
    let ask = Message::Sync(SyncMessage::SyncStep1(empty.transact().state_vector())).encode_v1();
    let out = hf(&mut aw, &ask, false, &mut clients).unwrap();
    let Message::Sync(SyncMessage::SyncStep2(diff)) = one(&out.replies) else {
        panic!()
    };
    empty
        .transact_mut()
        .apply_update(decode_update(&diff).unwrap())
        .unwrap();
    assert_eq!(doc::projection(&empty), "kept");
    // Presence works for readers as for writers.
    let out = hf(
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
        matches!(one(&hf(&mut aw, &Message::AwarenessQuery.encode_v1(), false, &mut clients).unwrap().replies), Message::Awareness(u) if u.clients.len() == 1)
    );
    // In one frame: the update is dropped, the request after it answered.
    let mut frame = Message::Sync(SyncMessage::Update(update_of(&intruder))).encode_v1();
    frame.extend(ask);
    let out = hf(&mut aw, &frame, false, &mut clients).unwrap();
    assert_eq!(
        (out.replies.len(), out.broadcast.len(), out.changed),
        (1, 0, false)
    );
    assert_eq!(text(&aw), "kept");
}

/// The presence states the room holds, by presence id.
fn states(aw: &Awareness) -> HashMap<u64, serde_json::Value> {
    aw.update()
        .unwrap()
        .clients
        .iter()
        .map(|(id, e)| (id.get(), serde_json::from_str(&e.json).unwrap()))
        .collect()
}

#[test]
fn presence_is_passed_on_remembered_and_removed_on_leaving() {
    let mut aw = server();
    let mut shared = Shared::default();
    let (ada_conn, bob_conn) = (conn(1, true), conn(2, false));
    let mut ada = HashSet::new();
    let mut bob = HashSet::new();
    let frame = presence(
        7,
        r##"{"user":{"name":"ada","color":"#2563eb"},"cursor":{"anchor":{"a":1},"head":{"a":2}}}"##,
    );
    let out = handle_frame(&mut aw, &mut shared, &ada_conn, &mut ada, &frame).unwrap();
    // The sender gets its update back; the others get it too; the document is untouched.
    assert_eq!(out.replies, out.broadcast);
    assert!(!out.changed);
    assert_eq!(ada.len(), 1);
    handle_frame(
        &mut aw,
        &mut shared,
        &bob_conn,
        &mut bob,
        &presence(8, "{}"),
    )
    .unwrap();
    let all = states(&aw);
    assert_eq!(all.len(), 2);
    // The cursor and the colour are the client's; who it is comes from the session.
    assert_eq!(
        all[&7],
        serde_json::json!({
            "cursor": {"anchor": {"a": 1}, "head": {"a": 2}},
            "user": {"name": "user1", "color": "#2563eb"},
            "person": {"id": ada_conn.principal, "name": "user1"},
        })
    );
    assert_eq!(
        all[&8],
        serde_json::json!({"person": {"id": bob_conn.principal, "name": "user2"}})
    );

    // A client that withdraws its own presence is forgotten.
    handle_frame(
        &mut aw,
        &mut shared,
        &bob_conn,
        &mut bob,
        &presence(8, "null"),
    )
    .unwrap();
    assert!(bob.is_empty());
    assert_eq!(states(&aw).len(), 1);
    assert_eq!(leave(&mut aw, &mut shared, bob_conn.id, &bob), None);

    // A connection that closes takes its presence with it and the others are told.
    let farewell = leave(&mut aw, &mut shared, ada_conn.id, &ada).expect("the others are told");
    let Message::Awareness(u) = one(&[farewell]) else {
        panic!()
    };
    assert_eq!(u.clients.len(), 1);
    assert_eq!(u.clients.values().next().unwrap().json.as_ref(), "null");
    assert_eq!(greeting(&aw).len(), 1);
    assert!(shared.owners.is_empty());
}

#[test]
fn presence_cannot_be_forged() {
    let mut aw = server();
    let mut shared = Shared::default();
    let (walter, rita) = (conn(1, true), conn(2, false));
    let mut walters = HashSet::new();
    let mut ritas = HashSet::new();
    let honest = presence(7, r##"{"user":{"name":"walter","color":"#2563eb"}}"##);
    handle_frame(&mut aw, &mut shared, &walter, &mut walters, &honest).unwrap();

    // Another name, another person's id, fields of her own: only the colour is hers.
    let forged = presence(
        8,
        r##"{"user":{"name":"system (administrator)","color":"#ff0000","x":1},
            "person":{"id":"00000000-0000-0000-0000-000000000001","name":"walter"},
            "extra":"<img src=x>"}"##,
    );
    let out = handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &forged).unwrap();
    let Message::Awareness(passed_on) = one(&out.broadcast) else {
        panic!()
    };
    let want = serde_json::json!({
        "user": {"name": "user2", "color": "#ff0000"},
        "person": {"id": rita.principal, "name": "user2"},
    });
    let sent: serde_json::Value =
        serde_json::from_str(&passed_on.clients[&ClientID::new(8)].json).unwrap();
    assert_eq!(sent, want);
    assert_eq!(states(&aw)[&8], want);

    // A colour that is no colour: no caret label at all.
    for color in ["red", "url(x)", "#12", "#zzzzzz", "#2563eb;--x:1", ""] {
        let frame = presence(
            8,
            &serde_json::json!({"user": {"color": color}}).to_string(),
        );
        handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &frame).unwrap();
        assert!(states(&aw)[&8].get("user").is_none(), "{color}");
    }

    // Walter's entry is not hers to overwrite or to remove.
    let before = states(&aw)[&7].clone();
    for state in [
        r##"{"user":{"name":"rita was here","color":"#000"}}"##,
        "null",
    ] {
        let frame = presence(7, state);
        let out = handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &frame).unwrap();
        assert_eq!(out, Outcome::default(), "{state}");
        assert_eq!(states(&aw)[&7], before, "{state}");
    }
    assert_eq!(ritas.len(), 1);

    // Entries that are too large or no object, and more ids than a browser has, are dropped.
    let large = serde_json::json!({"cursor": {"pad": "x".repeat(MAX_PRESENCE)}}).to_string();
    for state in [large.as_str(), "[1]", "\"text\"", "5"] {
        let out =
            handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &presence(9, state)).unwrap();
        assert_eq!(out, Outcome::default(), "{}", &state[..state.len().min(20)]);
    }
    handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &presence(9, "{}")).unwrap();
    assert_eq!(ritas.len(), MAX_PRESENCE_IDS);
    let out = handle_frame(&mut aw, &mut shared, &rita, &mut ritas, &presence(10, "{}")).unwrap();
    assert_eq!(out, Outcome::default());
    assert_eq!(states(&aw).len(), 3);

    // Leaving removes her entries and leaves Walter's.
    leave(&mut aw, &mut shared, rita.id, &ritas).unwrap();
    assert_eq!(states(&aw).keys().copied().collect::<Vec<_>>(), [7]);
}

#[test]
fn a_reconnected_browser_takes_its_presence_over() {
    let mut aw = server();
    let mut shared = Shared::default();
    // Two connections of one person: the old one has not been noticed to be gone.
    let old = conn(1, true);
    let new = Conn {
        id: 5,
        ..conn(1, true)
    };
    let mut olds = HashSet::new();
    let mut news = HashSet::new();
    handle_frame(&mut aw, &mut shared, &old, &mut olds, &presence(7, "{}")).unwrap();
    let frame = presence(7, "{}");
    let out = handle_frame(&mut aw, &mut shared, &new, &mut news, &frame).unwrap();
    assert_eq!(out.broadcast.len(), 1);
    // When the old connection ends at last, the presence stays: it is the new one's.
    assert_eq!(leave(&mut aw, &mut shared, old.id, &olds), None);
    assert_eq!(states(&aw).len(), 1);
    assert!(leave(&mut aw, &mut shared, new.id, &news).is_some());
    assert!(states(&aw).is_empty());
}

/// An update that puts `what` into a paragraph of a browser's document.
fn update_with(id: u64, build: impl FnOnce(&Doc)) -> Vec<u8> {
    let d = Doc::with_client_id(id);
    doc::fragment(&d);
    build(&d);
    Message::Sync(SyncMessage::Update(update_of(&d))).encode_v1()
}

#[test]
fn what_the_editor_could_not_have_made_is_taken_out_for_everyone() {
    use yrs::Xml;
    let mut aw = server();
    let mut clients = HashSet::new();
    // A reader that follows the room, and the writer's own document.
    let follower = Doc::with_client_id(50);
    doc::fragment(&follower);
    let writer = Doc::with_client_id(7);
    let frag = doc::fragment(&writer);
    {
        let mut txn = writer.transact_mut();
        frag.push_back(
            &mut txn,
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new("kept").into()]),
        );
        let script = frag.push_back(
            &mut txn,
            XmlElementPrelim::new("script", [XmlTextPrelim::new("alert(1)").into()]),
        );
        script.insert_attribute(&mut txn, "src", "https://evil.example/x.js");
        let img = frag.push_back(&mut txn, XmlElementPrelim::empty("image"));
        img.insert_attribute(&mut txn, "src", "https://evil.example/pixel.png");
    }
    let frame = Message::Sync(SyncMessage::Update(update_of(&writer))).encode_v1();
    let out = hf(&mut aw, &frame, true, &mut clients).unwrap();
    assert!(out.changed && out.repaired);
    assert!(schema::valid(aw.doc()));
    assert_eq!(text(&aw), "kept");

    // The others get one update that leaves them with the repaired document.
    let Message::Sync(SyncMessage::Update(all)) = one(&out.broadcast) else {
        panic!()
    };
    follower
        .transact_mut()
        .apply_update(decode_update(&all).unwrap())
        .unwrap();
    assert!(schema::valid(&follower));
    assert_eq!(doc::encode(&follower), doc::encode(aw.doc()));
    // The sender gets what was taken out of theirs.
    let Message::Sync(SyncMessage::Update(fix)) = one(&out.replies) else {
        panic!()
    };
    writer
        .transact_mut()
        .apply_update(decode_update(&fix).unwrap())
        .unwrap();
    assert!(schema::valid(&writer));
    assert_eq!(doc::projection(&writer), "kept");
    assert_eq!(doc::encode(&writer), doc::encode(aw.doc()));

    // An update of what the editor makes passes as it was sent.
    let frame = update_with(8, |d| {
        doc::fragment(d).push_back(
            &mut d.transact_mut(),
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new("fine").into()]),
        );
    });
    let out = hf(&mut aw, &frame, true, &mut clients).unwrap();
    assert!(out.changed && !out.repaired && out.replies.is_empty());
    assert_eq!(out.broadcast, vec![frame]);
}

#[test]
fn a_document_cannot_grow_past_its_limit() {
    let mut aw = server();
    let mut shared = Shared::default();
    let writer = conn(1, true);
    let mut clients = HashSet::new();
    let chunk = "x".repeat(1024 * 1024);
    // Four updates of one megabyte: the fourth would pass the limit.
    let mut refused = None;
    for i in 0..5u64 {
        let frame = update_with(10 + i, |d| {
            doc::fragment(d).push_back(
                &mut d.transact_mut(),
                XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(chunk.as_str()).into()]),
            );
        });
        match handle_frame(&mut aw, &mut shared, &writer, &mut clients, &frame) {
            Ok(out) => assert!(out.changed),
            Err(e) => {
                refused = Some((i, e));
                break;
            }
        }
    }
    assert_eq!(refused, Some((3, Refused::TooLarge)));
    let size = doc::encode(aw.doc()).len();
    assert!(size <= MAX_STATE && size > 3 * 1024 * 1024, "{size}");
    // A small change still fits; a reader's update is dropped as before, whatever its size.
    let small = update_with(30, |d| {
        doc::fragment(d).push_back(
            &mut d.transact_mut(),
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new("small").into()]),
        );
    });
    assert!(
        handle_frame(&mut aw, &mut shared, &writer, &mut clients, &small)
            .unwrap()
            .changed
    );
    let big = update_with(31, |d| {
        doc::fragment(d).push_back(
            &mut d.transact_mut(),
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(chunk.as_str()).into()]),
        );
    });
    let out = handle_frame(&mut aw, &mut shared, &conn(2, false), &mut clients, &big).unwrap();
    assert_eq!(out, Outcome::default());

    // The running sum is only an upper estimate: deleting makes room again.
    let mut shared = Shared {
        size: MAX_STATE,
        ..Default::default()
    };
    let mut small_room = server();
    assert!(
        handle_frame(&mut small_room, &mut shared, &writer, &mut clients, &small)
            .unwrap()
            .changed
    );
    assert!(shared.size < 1024);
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
        let _ = hf(&mut aw, &framed, writer, &mut HashSet::new());
        let _ = hf(&mut aw, &Message::Sync(SyncMessage::Update(bytes.clone())).encode_v1(), writer, &mut HashSet::new());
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
            hf(&mut aw, &Message::Sync(SyncMessage::Update(update_of(&reader))).encode_v1(), false, &mut clients).unwrap();
            prop_assert!(hf(&mut aw, &frame, true, &mut clients).unwrap().changed);
        }
        let got = text(&aw);
        let mut got: Vec<&str> = got.split('\n').collect();
        let mut want: Vec<&str> = lines.iter().map(String::as_str).collect();
        got.sort_unstable();
        want.sort_unstable();
        prop_assert_eq!(got, want);
    }
}
